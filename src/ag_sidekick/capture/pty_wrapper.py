"""Lightweight transparent POSIX PTY wrapper for Antigravity CLI.

Preserves native TUI colors, arrow keys, UTF-8 input, and SIGWINCH resizes
while passively sniffing interactive question/option prompts to build ag_capsule.md
in a non-blocking background thread.
"""

from __future__ import annotations

import os
import re
import sys
import threading
import time
from pathlib import Path

from ag_sidekick.capsule.builder import CapsuleInput, build_capsule
from ag_sidekick.capsule.transcript import discover_latest_transcript

_ANSI_ESCAPE_RE = re.compile(
    r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[()][A-Z0-9]|[@-Z\\-_])"
)
_OPTION_LINE_RE = re.compile(
    r"^\s*(?:[›❯▶►●○◉◯•*]\s+|\(?[A-Da-d1-4][.)]\s+|\[\s*[xX ]?\s*\]\s+)"
)
_YES_NO_RE = re.compile(r"\[[yY]/[nN]\]|\[[nN]/[yY]\]|\(yes/no\)")


def strip_ansi(text: str) -> str:
    """Remove ANSI/VT100 escape sequences from a shadow copy of terminal output."""
    cleaned = _ANSI_ESCAPE_RE.sub("", text)
    cleaned = cleaned.replace("\r\n", "\n").replace("\r", "\n")
    return cleaned


def detect_prompt_block(clean_text: str) -> str:
    """Detect an interactive question + options block in recent terminal output."""
    lines = [ln.rstrip() for ln in clean_text.splitlines() if ln.strip()]
    if not lines:
        return ""
    tail = lines[-24:]
    option_indices = [i for i, ln in enumerate(tail) if _OPTION_LINE_RE.match(ln)]
    has_question = any("?" in ln for ln in tail)
    has_yn = any(_YES_NO_RE.search(ln) for ln in tail[-4:])

    if len(option_indices) >= 2 and has_question:
        start = max(0, option_indices[0] - 4)
        return "\n".join(tail[start:]).strip()
    if has_yn:
        return "\n".join(tail[-6:]).strip()
    return ""


def _write_all(fd: int, data: bytes) -> None:
    """Write all bytes to a POSIX file descriptor, handling short writes and EINTR."""
    view = memoryview(data)
    written = 0
    total = len(data)
    while written < total:
        try:
            n = os.write(fd, view[written:])
        except InterruptedError:
            continue
        if n <= 0:
            break
        written += n


def run_pty_wrap(
    command: list[str],
    *,
    workspace: Path | None = None,
    capsule_path: Path | None = None,
    max_words: int = 2400,
) -> int:
    """Run `command` inside a transparent PTY that passively builds ag_capsule.md."""
    if sys.platform == "win32":
        sys.stderr.write(
            "[ag-sidekick] PTY wrapping is POSIX-only (Linux/macOS).\n"
            "On Windows, use `ag-sidekick install-hooks --global` and `ag-sidekick watch` instead.\n"
        )
        return 2

    # POSIX-only stdlib modules imported lazily inside non-win32 guard for cross-platform safety.
    import fcntl
    import pty
    import select
    import signal
    import struct
    import subprocess
    import termios
    import tty

    ws = (workspace or Path.cwd()).resolve()
    master_fd, slave_fd = pty.openpty()
    slave_closed = False

    stdin_fd = sys.stdin.fileno()
    stdout_fd = sys.stdout.fileno()
    stdin_is_tty = os.isatty(stdin_fd)
    old_termios = termios.tcgetattr(stdin_fd) if stdin_is_tty else None
    prev_sigwinch = signal.getsignal(signal.SIGWINCH) if hasattr(signal, "SIGWINCH") else None
    sigwinch_installed = False

    def _sync_winsize(*_args: object) -> None:
        if not stdin_is_tty:
            return
        try:
            packed = fcntl.ioctl(stdin_fd, termios.TIOCGWINSZ, struct.pack("HHHH", 0, 0, 0, 0))
            fcntl.ioctl(master_fd, termios.TIOCSWINSZ, packed)
        except OSError:
            pass

    proc: subprocess.Popen[bytes] | None = None

    try:
        _sync_winsize()
        if hasattr(signal, "SIGWINCH"):
            signal.signal(signal.SIGWINCH, _sync_winsize)
            sigwinch_installed = True

        try:
            proc = subprocess.Popen(
                command,
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=slave_fd,
                close_fds=True,
                start_new_session=True,
            )
        except FileNotFoundError:
            sys.stderr.write(f"[ag-sidekick] command not found: {command[0]}\n")
            return 127

        os.close(slave_fd)
        slave_closed = True

        ring_buf = bytearray()
        max_ring = 32768
        last_output_ts = 0.0
        last_build_ts = 0.0
        last_prompt_sig = ""
        pending_check = False

        def _async_build(prompt_text: str) -> None:
            try:
                tr = discover_latest_transcript(ws)
                build_capsule(
                    CapsuleInput(
                        workspace=ws,
                        event="pty:prompt_detected",
                        question_text=prompt_text,
                        transcript_path=tr,
                    ),
                    capsule_path=capsule_path,
                    max_words=max_words,
                )
            except Exception:
                pass

        if stdin_is_tty:
            tty.setraw(stdin_fd)

        while True:
            watch_fds = [master_fd]
            if stdin_is_tty:
                watch_fds.append(stdin_fd)

            try:
                rlist, _, _ = select.select(watch_fds, [], [], 0.25)
            except InterruptedError:
                continue

            if master_fd in rlist:
                try:
                    data = os.read(master_fd, 4096)
                except OSError:
                    break
                if not data:
                    break
                _write_all(stdout_fd, data)
                ring_buf.extend(data)
                if len(ring_buf) > max_ring:
                    del ring_buf[: len(ring_buf) - max_ring]
                last_output_ts = time.monotonic()
                pending_check = True

            if stdin_is_tty and stdin_fd in rlist:
                try:
                    user_bytes = os.read(stdin_fd, 1024)
                except OSError:
                    break
                if not user_bytes:
                    break
                _write_all(master_fd, user_bytes)

            now = time.monotonic()
            if pending_check and (now - last_output_ts) >= 0.35 and (now - last_build_ts) >= 1.5:
                pending_check = False
                clean = strip_ansi(ring_buf.decode("utf-8", errors="ignore"))
                detected = detect_prompt_block(clean)
                if detected and detected != last_prompt_sig:
                    last_prompt_sig = detected
                    last_build_ts = now
                    threading.Thread(target=_async_build, args=(detected,), daemon=True).start()

            if proc.poll() is not None and master_fd not in rlist:
                break
    finally:
        if old_termios is not None:
            try:
                termios.tcsetattr(stdin_fd, termios.TCSADRAIN, old_termios)
            except OSError:
                pass
        if sigwinch_installed and prev_sigwinch is not None and hasattr(signal, "SIGWINCH"):
            signal.signal(signal.SIGWINCH, prev_sigwinch)
        if not slave_closed:
            try:
                os.close(slave_fd)
            except OSError:
                pass
        try:
            os.close(master_fd)
        except OSError:
            pass

    return proc.wait() if proc is not None else 1
