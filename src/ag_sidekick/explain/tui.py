"""Phase 2 — Mode B: Ephemeral Read-Only Multi-Turn TUI & Kitty Split (`ag-sidekick ask`).

Guarantees:
- Strictly Read-Only: never writes to Antigravity transcripts, brain/, or workspace files.
- Ephemeral: pressing Esc (at any time) or q (on empty prompt / '/q') clears all in-memory
  history, closes any pre-warmed `agy` worker, and deletes temporary sidekick conversations.
- Supports wait-first UX (type your question directly, or hit empty Enter to auto-explain A/B/C),
  `/deep <question>` Read-Only file exploration, and interactive Model Picker (`m` / `/model`).
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from typing import Callable, Iterator

from ag_sidekick.capsule.builder import count_words
from ag_sidekick.capsule.transcript import discover_latest_transcript
from ag_sidekick.config import SidekickConfig, resolve_provider_and_model, save_default_model
from ag_sidekick.explain.agy_backend import AgyStreamSession, list_agy_models
from ag_sidekick.explain.clipboard_mode import load_or_build_capsule, resolve_effective_workspace, run_copy_mode
from ag_sidekick.explain.llm import LLMError, has_llm_credentials, stream_chat
from ag_sidekick.platform.paths import get_meta_path
from ag_sidekick.prompts import (
    build_agy_first_turn_prompt,
    build_agy_followup_prompt,
    build_tui_system_prompt,
    initial_tui_user_message,
)
from ag_sidekick.redact import redact_text

try:
    from rich.console import Console as _RichConsole
    from rich.live import Live as _RichLive
    from rich.markdown import Markdown as _RichMarkdown
    from rich.markup import escape as _rich_escape
    from rich.panel import Panel as _RichPanel

    _HAS_RICH = True
except ImportError:
    _HAS_RICH = False

_ANSI_RESET = "\033[0m"
_ANSI_BOLD = "\033[1m"
_ANSI_DIM = "\033[2m"
_ANSI_CYAN = "\033[36m"
_ANSI_GREEN = "\033[32m"
_ANSI_YELLOW = "\033[33m"
_ANSI_RED = "\033[31m"

_API_MODEL_SUGGESTIONS: dict[str, list[tuple[str, str]]] = {
    "gemini": [
        ("gemini-2.5-flash-lite", "Gemini 2.5 Flash-Lite — fastest/cheapest"),
        ("gemini-2.5-flash", "Gemini 2.5 Flash — balanced"),
        ("gemini-2.5-pro", "Gemini 2.5 Pro — deep reasoning"),
    ],
    "openai": [
        ("gpt-4o-mini", "GPT-4o mini"),
        ("gpt-4.1-mini", "GPT-4.1 mini"),
        ("qwen2.5:7b", "Ollama local qwen2.5:7b"),
    ],
}


class _Renderer:
    """Renders panels and streaming markdown via Rich if installed, else pure ANSI."""

    def __init__(self, *, lang: str = "vi") -> None:
        self._console = _RichConsole() if _HAS_RICH else None
        self._lang = lang

    def banner(self, title: str, subtitle: str, keybinds: str) -> None:
        if self._console is not None:
            body = f"[bold]{_rich_escape(subtitle)}[/bold]\n[dim]{_rich_escape(keybinds)}[/dim]"
            self._console.print(_RichPanel(body, title=_rich_escape(title), border_style="cyan"))
            return
        bar = "=" * 72
        sys.stdout.write(f"\n{_ANSI_CYAN}{bar}{_ANSI_RESET}\n")
        sys.stdout.write(f"{_ANSI_BOLD}{_ANSI_CYAN}{title}{_ANSI_RESET}\n")
        sys.stdout.write(f"{subtitle}\n")
        sys.stdout.write(f"{_ANSI_DIM}{keybinds}{_ANSI_RESET}\n")
        sys.stdout.write(f"{_ANSI_CYAN}{bar}{_ANSI_RESET}\n\n")
        sys.stdout.flush()

    def info(self, text: str) -> None:
        if self._console is not None:
            self._console.print(f"[dim]{_rich_escape(text)}[/dim]")
            return
        sys.stdout.write(f"{_ANSI_DIM}{text}{_ANSI_RESET}\n")
        sys.stdout.flush()

    def warn(self, text: str) -> None:
        if self._console is not None:
            self._console.print(f"[yellow]{_rich_escape(text)}[/yellow]")
            return
        sys.stdout.write(f"{_ANSI_YELLOW}{text}{_ANSI_RESET}\n")
        sys.stdout.flush()

    def error(self, text: str) -> None:
        if self._console is not None:
            self._console.print(f"[bold red]{_rich_escape(text)}[/bold red]")
            return
        sys.stdout.write(f"{_ANSI_RED}{text}{_ANSI_RESET}\n")
        sys.stdout.flush()

    def stream_assistant(self, chunks: Iterator[str]) -> str:
        full_parts: list[str] = []
        thinking_label = "_thinking..._" if self._lang == "en" else "_đang suy nghĩ..._"
        try:
            if self._console is not None:
                with _RichLive(_RichMarkdown(thinking_label), console=self._console, refresh_per_second=12) as live:
                    for chunk in chunks:
                        full_parts.append(chunk)
                        live.update(_RichMarkdown("".join(full_parts)))
                self._console.print()
                return "".join(full_parts)

            sys.stdout.write(f"{_ANSI_GREEN}{_ANSI_BOLD}Sidekick>{_ANSI_RESET} ")
            sys.stdout.flush()
            for chunk in chunks:
                full_parts.append(chunk)
                sys.stdout.write(chunk)
                sys.stdout.flush()
            sys.stdout.write("\n\n")
            sys.stdout.flush()
            return "".join(full_parts)
        finally:
            close_fn = getattr(chunks, "close", None)
            if callable(close_fn):
                try:
                    close_fn()
                except Exception:
                    pass


def _classify_submitted_line(text: str) -> tuple[str, str]:
    stripped = text.strip()
    if not stripped:
        return "auto_explain", ""
    if stripped in ("q", "Q", "/q", "/quit", "/exit", "\x1b"):
        return "quit", ""
    if stripped == "/copy":
        return "copy", ""
    if stripped == "/reload":
        return "reload", ""
    if stripped == "/model" or stripped.startswith("/model "):
        return "model", stripped[6:].strip()
    if stripped == "/deep" or stripped.startswith("/deep "):
        return "deep", stripped[5:].strip()
    return "message", stripped


def _read_input_posix(prompt: str, *, allow_shortcuts: bool = True) -> tuple[str, str]:
    """Raw POSIX TTY input reader supporting instant Esc/q/m/c/r & UTF-8 Vietnamese."""
    import select
    import termios
    import tty

    fd = sys.stdin.fileno()
    old_settings = termios.tcgetattr(fd)
    buf: list[str] = []

    sys.stdout.write(prompt)
    sys.stdout.flush()
    try:
        tty.setraw(fd)
        while True:
            b = os.read(fd, 1)
            if not b:
                sys.stdout.write("\r\n")
                return "quit", ""
            byte = b[0]

            # Ctrl+C or Ctrl+D
            if byte in (3, 4):
                sys.stdout.write("\r\n")
                return "quit", ""

            # Enter
            if byte in (10, 13):
                sys.stdout.write("\r\n")
                sys.stdout.flush()
                return _classify_submitted_line("".join(buf))

            # Escape or ANSI escape sequence (arrows, etc.)
            if byte == 27:
                ready, _, _ = select.select([fd], [], [], 0.03)
                if not ready:
                    sys.stdout.write("\r\n")
                    sys.stdout.flush()
                    return "quit", ""
                while True:
                    r2, _, _ = select.select([fd], [], [], 0.01)
                    if not r2:
                        break
                    os.read(fd, 16)
                continue

            # Backspace / Delete
            if byte in (8, 127):
                if buf:
                    buf.pop()
                    sys.stdout.write("\b \b")
                    sys.stdout.flush()
                continue

            # Decode UTF-8 multi-byte sequence (e.g. Vietnamese characters)
            raw_char = bytearray([byte])
            if byte >= 0xC0:
                expected = 2 if (byte & 0xE0) == 0xC0 else (3 if (byte & 0xF0) == 0xE0 else 4)
                while len(raw_char) < expected:
                    nxt = os.read(fd, 1)
                    if not nxt:
                        break
                    raw_char.append(nxt[0])

            try:
                ch = raw_char.decode("utf-8")
            except UnicodeDecodeError:
                continue

            if allow_shortcuts and not buf:
                if ch in ("q", "Q"):
                    sys.stdout.write("\r\n")
                    sys.stdout.flush()
                    return "quit", ""
                if ch == "m":
                    sys.stdout.write("\r\n")
                    sys.stdout.flush()
                    return "model", ""
                if ch == "c":
                    sys.stdout.write("\r\n")
                    sys.stdout.flush()
                    return "copy", ""
                if ch == "r":
                    sys.stdout.write("\r\n")
                    sys.stdout.flush()
                    return "reload", ""

            if ch.isprintable():
                buf.append(ch)
                sys.stdout.write(ch)
                sys.stdout.flush()
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old_settings)


def _read_input_windows(prompt: str, *, allow_shortcuts: bool = True) -> tuple[str, str]:
    """Windows TTY input reader using msvcrt.getwch()."""
    import msvcrt  # type: ignore[import-not-found]

    buf: list[str] = []
    sys.stdout.write(prompt)
    sys.stdout.flush()
    while True:
        ch = msvcrt.getwch()  # type: ignore[attr-defined]
        if ch in ("\x03", "\x04", "\x1b"):
            sys.stdout.write("\n")
            return "quit", ""
        if ch in ("\r", "\n"):
            sys.stdout.write("\n")
            return _classify_submitted_line("".join(buf))
        if ch in ("\x00", "\xe0"):
            msvcrt.getwch()
            continue
        if ch == "\x08":
            if buf:
                buf.pop()
                sys.stdout.write("\b \b")
                sys.stdout.flush()
            continue
        if allow_shortcuts and not buf:
            if ch in ("q", "Q"):
                sys.stdout.write("\n")
                return "quit", ""
            if ch == "m":
                sys.stdout.write("\n")
                return "model", ""
            if ch == "c":
                sys.stdout.write("\n")
                return "copy", ""
            if ch == "r":
                sys.stdout.write("\n")
                return "reload", ""
        if ch.isprintable():
            buf.append(ch)
            sys.stdout.write(ch)
            sys.stdout.flush()


def read_user_input(prompt: str = "Ask> ", *, allow_shortcuts: bool = True) -> tuple[str, str]:
    """Read next user action from TTY or piped stdin."""
    if not sys.stdin.isatty():
        line = sys.stdin.readline()
        if not line:
            return "quit", ""
        raw = line.rstrip("\r\n")
        if allow_shortcuts and raw.strip() in ("m", "c", "r"):
            mapping = {"m": "model", "c": "copy", "r": "reload"}
            return mapping[raw.strip()], ""
        return _classify_submitted_line(raw)

    if sys.platform == "win32":
        return _read_input_windows(prompt, allow_shortcuts=allow_shortcuts)
    return _read_input_posix(prompt, allow_shortcuts=allow_shortcuts)


def _read_meta_preview(capsule_path: Path) -> tuple[str, str]:
    meta_path = get_meta_path(capsule_path)
    if not meta_path.is_file():
        return "", ""
    try:
        meta = json.loads(meta_path.read_text(encoding="utf-8", errors="replace"))
        return str(meta.get("workspace_name") or ""), str(meta.get("question_preview") or "")
    except Exception:
        return "", ""


def _capsule_is_stale(capsule_path: Path, workspace: Path) -> bool:
    """Return True if workspace's newest transcript is newer than the current capsule."""
    if not capsule_path.is_file():
        return True
    try:
        cap_mtime = capsule_path.stat().st_mtime
    except OSError:
        return True
    tr = discover_latest_transcript(workspace)
    if tr is None:
        return False
    try:
        return tr.stat().st_mtime > (cap_mtime + 0.2)
    except OSError:
        return False


def _pick_model_interactive(
    renderer: _Renderer,
    provider: str,
    current_model: str,
    cached_models: list[tuple[str, str]] | None,
) -> tuple[str | None, list[tuple[str, str]]]:
    """Show a compact numbered Model Picker and return (selected_model_or_None, model_list)."""
    models = cached_models
    if not models:
        if provider == "agy":
            renderer.info("Đang tải danh sách model từ `agy models`...")
            models = list_agy_models()
        else:
            models = list(_API_MODEL_SUGGESTIONS.get(provider, _API_MODEL_SUGGESTIONS["gemini"]))

    lines = ["Chọn model (nhập số hoặc tên model, Enter/Esc để giữ nguyên):"]
    for idx, (mid, label) in enumerate(models, start=1):
        mark = "*" if mid == current_model else " "
        lines.append(f"  {mark} {idx:>2}. {mid}  ({label})")
    renderer.info("\n".join(lines))

    action, raw = read_user_input("Model # or id> ", allow_shortcuts=False)
    if action in ("quit", "auto_explain"):
        return None, models
    choice = raw.strip()
    if not choice:
        return None, models
    if choice.isdigit():
        num = int(choice)
        if 1 <= num <= len(models):
            return models[num - 1][0], models
        renderer.warn(f"Số không hợp lệ: {choice}")
        return None, models
    return choice, models


def run_ask_tui(
    cfg: SidekickConfig,
    *,
    initial_question: str = "",
    refresh: bool = False,
    auto_explain: bool = False,
    workspace: Path | None = None,
    stream_fn: Callable[[list[dict[str, str]], str, SidekickConfig], Iterator[str]] | None = None,
    agy_session_factory: Callable[..., AgyStreamSession] = AgyStreamSession,
) -> int:
    """Run the strictly read-only, ephemeral multi-turn side-channel TUI."""
    renderer = _Renderer(lang=cfg.lang)
    ws, _ = resolve_effective_workspace(cfg.capsule_path, workspace)

    should_refresh = refresh or _capsule_is_stale(cfg.capsule_path, ws)
    capsule_md, _ = load_or_build_capsule(cfg, refresh=should_refresh, workspace=ws)
    safe_capsule, _ = redact_text(capsule_md)
    system_prompt = build_tui_system_prompt(safe_capsule, lang=cfg.lang)

    provider, active_model, _ = resolve_provider_and_model(cfg)
    active_deep_model = cfg.agy_deep_model if provider == "agy" else active_model
    ws_name, q_preview = _read_meta_preview(cfg.capsule_path)
    words = count_words(safe_capsule)

    title = f"ag-sidekick · Read-Only ({provider}/{active_model})"
    subtitle = (
        f"Workspace: {ws_name or ws.name} | Capsule: {words}w | Deep: {active_deep_model}"
        + (f"\nQuestion: {q_preview}" if q_preview else "")
    )
    keybinds = "[Enter trống: giải thích A/B/C] [m: đổi model] [/deep <câu hỏi>: đọc sâu] [c: copy] [Esc/q: đóng]"
    renderer.banner(title, subtitle, keybinds)

    # Strictly in-memory ephemeral history — NEVER written to disk or Antigravity logs.
    history: list[dict[str, str]] = []
    cached_models: list[tuple[str, str]] | None = None
    agy_session: AgyStreamSession | None = None
    use_custom_stream = stream_fn is not None

    if provider == "agy" and not use_custom_stream:
        agy_session = agy_session_factory(
            workspace=ws,
            model=active_model,
            deep=False,
            timeout_seconds=cfg.timeout_seconds,
        )
        # Pre-warm `agy` in background while user reads banner & types their question!
        agy_session.start_async()

    def _run_turn(user_msg: str, *, deep: bool = False) -> None:
        safe_user, _ = redact_text(user_msg)
        prior_snapshot = list(history)
        history.append({"role": "user", "content": safe_user})
        try:
            if use_custom_stream and stream_fn is not None:
                reply = renderer.stream_assistant(stream_fn(history, system_prompt, cfg))
            elif provider == "agy" and agy_session is not None:
                target_model = active_deep_model if deep else active_model
                if deep:
                    renderer.info(f"[deep read-only · {target_model}] có thể đọc thêm file (chặn ghi/lệnh)...")
                agy_session.switch(model=target_model, deep=deep)
                if agy_session.turns_sent == 0:
                    prompt = build_agy_first_turn_prompt(
                        safe_capsule,
                        safe_user,
                        lang=cfg.lang,
                        deep=deep,
                        prior_history=prior_snapshot if prior_snapshot else None,
                    )
                else:
                    prompt = build_agy_followup_prompt(safe_user, lang=cfg.lang, deep=deep)
                reply = renderer.stream_assistant(
                    agy_session.send_turn(prompt, on_status=renderer.info)
                )
            else:
                cfg.model = active_model
                reply = renderer.stream_assistant(stream_chat(history, system_prompt, cfg))

            if reply:
                history.append({"role": "assistant", "content": reply})
        except LLMError as exc:
            history.pop()
            renderer.error(f"Error: {exc}")
        except KeyboardInterrupt:
            history.pop()
            renderer.warn("(stream interrupted)")

    try:
        creds_ok, _ = has_llm_credentials(cfg)
        if not creds_ok and not use_custom_stream:
            renderer.warn(
                "Chưa tìm thấy `agy` hoặc API key cho Mode B.\n"
                "  • Đăng nhập `agy` để dùng trực tiếp (không cần key ngoài), hoặc:\n"
                "  • export GEMINI_API_KEY='...' / AG_SIDEKICK_BASE_URL='http://localhost:11434/v1'\n"
                "  • Bấm [c] để copy prompt sang Clipboard (0 token) hoặc [Esc]/[q] để thoát."
            )
        elif initial_question.strip():
            _run_turn(initial_question.strip(), deep=False)
        elif auto_explain:
            _run_turn(initial_tui_user_message(lang=cfg.lang), deep=False)

        while True:
            prompt_label = f"Ask ({active_model})> "
            action, text = read_user_input(prompt_label)
            if action == "quit":
                break
            if action == "auto_explain":
                _run_turn(initial_tui_user_message(lang=cfg.lang), deep=False)
                continue
            if action == "deep":
                q_deep = text.strip() or initial_tui_user_message(lang=cfg.lang)
                _run_turn(q_deep, deep=True)
                continue
            if action == "model":
                arg = text.strip()
                if arg == "save":
                    try:
                        saved_path = save_default_model(active_model, deep=False, provider=provider)
                        renderer.info(f"Đã lưu model mặc định `{active_model}` vào {saved_path}")
                    except OSError as exc:
                        renderer.error(f"Không thể lưu model mặc định: {exc}")
                    continue
                if arg.startswith("save "):
                    to_save = arg[5:].strip()
                    if to_save:
                        active_model = to_save
                        cfg.model = active_model
                        if agy_session is not None:
                            agy_session.switch(model=active_model, deep=False)
                            agy_session.start_async()
                        try:
                            saved_path = save_default_model(active_model, deep=False, provider=provider)
                            renderer.info(f"Đã chuyển & lưu mặc định `{active_model}` vào {saved_path}")
                        except OSError as exc:
                            renderer.error(f"Đã chuyển model nhưng không thể lưu cấu hình: {exc}")
                    continue
                if arg:
                    chosen: str | None = arg
                else:
                    chosen, cached_models = _pick_model_interactive(renderer, provider, active_model, cached_models)
                if chosen and chosen != active_model:
                    active_model = chosen
                    cfg.model = active_model
                    if agy_session is not None:
                        agy_session.switch(model=active_model, deep=False)
                        agy_session.start_async()
                    renderer.info(
                        f"Đã đổi model sang `{active_model}` (gõ `/model save` nếu muốn lưu làm mặc định)."
                    )
                continue
            if action == "copy":
                run_copy_mode(cfg, refresh=False, to_stdout=False, notify=True, workspace=ws)
                continue
            if action == "reload":
                capsule_md, _ = load_or_build_capsule(cfg, refresh=True, workspace=ws)
                safe_capsule, _ = redact_text(capsule_md)
                system_prompt = build_tui_system_prompt(safe_capsule, lang=cfg.lang)
                history.clear()
                if agy_session is not None:
                    agy_session.switch(model=active_model, deep=False, force=True)
                    agy_session.start_async()
                renderer.info(f"Đã tải lại capsule ({count_words(safe_capsule)}w) và làm mới phiên phụ.")
                continue
            if action == "message" and text:
                _run_turn(text, deep=False)
    finally:
        # Ephemeral guarantee: wipe all in-memory turns & clean temporary `agy` conversations.
        history.clear()
        if agy_session is not None:
            agy_session.close(clean_conversations=True, detached_cleanup=True)
        renderer.info("Session closed — ephemeral side-channel memory cleared (0 lines written to main agent).")

    return 0
