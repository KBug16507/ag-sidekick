"""Persistent pre-warmed Antigravity CLI (`agy`) stream-json backend.

Provides:
- Zero-external-API-key side-channel answers using the user's logged-in `agy`.
- Background pre-warming while the user types so Turn 1 feels fast and Turn 2+ uses prompt cache.
- Strict Read-Only enforcement via `--settings` permissions (0 tools in fast mode; read_file only in /deep).
- Loop guard (`AG_SIDEKICK_INTERNAL=1`) so child `agy` hooks never overwrite `ag_capsule.md`.
- Detached zero-trace cleanup (`agy conversations clean --yes <ids...>`) on exit.
"""

from __future__ import annotations

import json
import os
import queue
import shutil
import subprocess
import sys
import threading
import time
from collections import deque
from pathlib import Path
from typing import Callable, Iterator

from ag_sidekick.explain.llm import LLMError

FALLBACK_AGY_MODELS: list[tuple[str, str]] = [
    ("gemini-4-hydrogen-low", "Gemini 4 Hydrogen (Low) — fastest/lightest"),
    ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"),
    ("gemini-4-carbon-low", "Gemini 4 Carbon (Low) — balanced /deep default"),
    ("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
    ("gemini-4-neon-low", "Gemini 4 Neon (Low) — deep reasoning"),
    ("claude-sonnet-5-5-low", "Claude Sonnet 5.5 (Low)"),
]


def build_agy_settings(*, deep: bool = False) -> str:
    """Build strict Read-Only `--settings` JSON for the sidekick `agy` worker."""
    if deep:
        policy = {
            "notifications": False,
            "toolPermission": "request-review",
            "permissions": {
                "allow": ["read_file(*)"],
                "deny": [
                    "write_file(*)",
                    "command(*)",
                    "execute_url(*)",
                    "download_url(*)",
                    "mcp(*)",
                ],
            },
        }
    else:
        policy = {
            "notifications": False,
            "toolPermission": "request-review",
            "permissions": {
                "deny": [
                    "write_file(*)",
                    "command(*)",
                    "read_file(*)",
                    "read_url(*)",
                    "execute_url(*)",
                    "download_url(*)",
                    "mcp(*)",
                ],
            },
        }
    return json.dumps(policy, separators=(",", ":"))


def parse_agy_models_output(raw: str) -> list[tuple[str, str]]:
    """Parse `agy models` stdout lines (`<id>\\t<label>`) into (model_id, label) pairs."""
    models: list[tuple[str, str]] = []
    seen: set[str] = set()
    for line in raw.splitlines():
        stripped = line.strip()
        if not stripped or stripped.lower().startswith("fetching "):
            continue
        if "\t" in stripped:
            mid, label = stripped.split("\t", 1)
        else:
            parts = stripped.split(None, 1)
            mid = parts[0]
            label = parts[1] if len(parts) > 1 else parts[0]
        mid = mid.strip()
        label = label.strip()
        if not mid or mid in seen or mid.startswith("-"):
            continue
        seen.add(mid)
        models.append((mid, label or mid))
    return models


def list_agy_models(*, timeout: float = 6.0) -> list[tuple[str, str]]:
    """Fetch available models from `agy models`, falling back to a curated list."""
    agy_bin = shutil.which("agy")
    if not agy_bin:
        return list(FALLBACK_AGY_MODELS)
    try:
        proc = subprocess.run(
            [agy_bin, "models"],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            check=False,
        )
        if proc.returncode == 0:
            parsed = parse_agy_models_output(proc.stdout)
            if parsed:
                return parsed
    except Exception:
        pass
    return list(FALLBACK_AGY_MODELS)


def cleanup_agy_conversations(conversation_ids: list[str], *, detached: bool = True) -> None:
    """Delete ephemeral sidekick conversations from Antigravity's local store."""
    unique_ids = [cid for cid in dict.fromkeys(conversation_ids) if cid]
    if not unique_ids:
        return
    agy_bin = shutil.which("agy")
    if not agy_bin:
        return
    cmd = [agy_bin, "conversations", "clean", "--yes", *unique_ids]
    try:
        if detached:
            kwargs: dict[str, object] = {
                "stdin": subprocess.DEVNULL,
                "stdout": subprocess.DEVNULL,
                "stderr": subprocess.DEVNULL,
            }
            if sys.platform != "win32":
                kwargs["start_new_session"] = True
            else:
                kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)
            subprocess.Popen(cmd, **kwargs)  # type: ignore[arg-type]
        else:
            subprocess.run(
                cmd,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=10,
                check=False,
            )
    except Exception:
        pass


class AgyStreamSession:
    """Persistent, pre-warmed `agy --input-format stream-json --output-format stream-json` session."""

    def __init__(
        self,
        *,
        workspace: Path,
        model: str,
        deep: bool = False,
        timeout_seconds: float = 60.0,
        agy_bin: str | None = None,
    ) -> None:
        self.workspace = workspace
        self.model = model
        self.deep = deep
        self.timeout_seconds = max(15.0, float(timeout_seconds))
        self._agy_bin = agy_bin or shutil.which("agy") or "agy"

        self._lock = threading.Lock()
        self._proc: subprocess.Popen[str] | None = None
        self._stdout_queue: queue.Queue[str | None] = queue.Queue()
        self._stderr_lines: deque[str] = deque(maxlen=40)
        self._reader_thread: threading.Thread | None = None
        self._stderr_thread: threading.Thread | None = None
        self._init_done = False
        self._closed = False
        self.conversation_ids: list[str] = []
        self.turns_sent = 0

    @property
    def is_ready(self) -> bool:
        return self._init_done and self._proc is not None and self._proc.poll() is None

    def _build_env(self) -> dict[str, str]:
        # Strip parent ANTIGRAVITY_* vars for full isolation and set internal hook guard.
        env = {k: v for k, v in os.environ.items() if not k.startswith("ANTIGRAVITY_")}
        env["AG_SIDEKICK_INTERNAL"] = "1"
        return env

    def _record_event_metadata(self, proc: subprocess.Popen[str], line: str) -> None:
        stripped = line.strip()
        if not stripped:
            return
        try:
            obj = json.loads(stripped)
        except json.JSONDecodeError:
            return
        if not isinstance(obj, dict):
            return
        ev = obj.get("event")
        cid = ""
        if ev == "init":
            cid = str(obj.get("conversation_id") or "").strip()
        elif ev == "step_update" and isinstance(obj.get("step_update"), dict):
            cid = str(obj["step_update"].get("conversation_id") or "").strip()
        elif ev == "result" and isinstance(obj.get("result"), dict):
            cid = str(obj["result"].get("conversation_id") or "").strip()

        if ev == "init" or cid:
            with self._lock:
                if ev == "init" and self._proc is proc:
                    self._init_done = True
                if cid and cid not in self.conversation_ids:
                    self.conversation_ids.append(cid)

    def _reader_loop(self, proc: subprocess.Popen[str], q: queue.Queue[str | None]) -> None:
        assert proc.stdout is not None
        try:
            for line in proc.stdout:
                self._record_event_metadata(proc, line)
                q.put(line)
        except Exception:
            pass
        finally:
            q.put(None)

    @staticmethod
    def _stderr_reader_loop(proc: subprocess.Popen[str], stderr_buf: deque[str]) -> None:
        if proc.stderr is None:
            return
        try:
            for line in proc.stderr:
                stderr_buf.append(line)
        except Exception:
            pass

    def _spawn_locked(self) -> None:
        if self._closed:
            raise LLMError("Sidekick agy session is closed.")
        if self._proc is not None and self._proc.poll() is None:
            return

        if not shutil.which(self._agy_bin) and not Path(self._agy_bin).is_file():
            raise LLMError("`agy` binary not found on PATH. Install Antigravity CLI or configure GEMINI_API_KEY.")

        settings_json = build_agy_settings(deep=self.deep)
        cmd = [
            self._agy_bin,
            "--model",
            self.model,
            "--disable-slash-commands",
            "--settings",
            settings_json,
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ]
        self._stdout_queue = queue.Queue()
        self._stderr_lines = deque(maxlen=40)
        self._init_done = False
        self.turns_sent = 0
        self._proc = subprocess.Popen(
            cmd,
            cwd=str(self.workspace) if self.workspace.is_dir() else None,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            env=self._build_env(),
        )
        self._reader_thread = threading.Thread(
            target=self._reader_loop,
            args=(self._proc, self._stdout_queue),
            daemon=True,
        )
        self._reader_thread.start()
        self._stderr_thread = threading.Thread(
            target=self._stderr_reader_loop,
            args=(self._proc, self._stderr_lines),
            daemon=True,
        )
        self._stderr_thread.start()

    def start_async(self) -> None:
        """Pre-spawn the `agy` worker in a background thread while the user types."""

        def _warm() -> None:
            try:
                with self._lock:
                    if not self._closed:
                        self._spawn_locked()
            except Exception:
                pass

        threading.Thread(target=_warm, daemon=True).start()

    def _stop_current_locked(self) -> None:
        proc = self._proc
        self._proc = None
        self._init_done = False
        self.turns_sent = 0
        if proc is None:
            return
        try:
            if proc.stdin and not proc.stdin.closed:
                proc.stdin.close()
        except OSError:
            pass
        try:
            proc.wait(timeout=1.5)
        except Exception:
            try:
                proc.terminate()
                proc.wait(timeout=1.5)
            except Exception:
                try:
                    proc.kill()
                except Exception:
                    pass
        for stream in (proc.stdout, proc.stderr):
            if stream is not None:
                try:
                    if not stream.closed:
                        stream.close()
                except Exception:
                    pass

    def switch(self, *, model: str | None = None, deep: bool | None = None, force: bool = False) -> None:
        """Switch model and/or Read-Only `/deep` mode, resetting the worker cleanly."""
        new_model = model if model is not None else self.model
        new_deep = deep if deep is not None else self.deep
        with self._lock:
            if (
                not force
                and new_model == self.model
                and new_deep == self.deep
                and self._proc is not None
                and self._proc.poll() is None
            ):
                return
            self._stop_current_locked()
            self.model = new_model
            self.deep = new_deep

    def send_turn(
        self,
        prompt: str,
        *,
        on_status: Callable[[str], None] | None = None,
    ) -> Iterator[str]:
        """Send one user prompt to the warm `agy` stream-json session and yield text chunks."""
        with self._lock:
            self._spawn_locked()
            proc = self._proc
            q = self._stdout_queue
            stderr_buf = self._stderr_lines
            stderr_thread = self._stderr_thread
        assert proc is not None and proc.stdin is not None

        payload = json.dumps({"event": "user", "message": {"content": prompt}}, ensure_ascii=False)
        try:
            proc.stdin.write(payload + "\n")
            proc.stdin.flush()
        except OSError as exc:
            with self._lock:
                self._stop_current_locked()
            raise LLMError(f"Failed to send prompt to `agy`: {exc}") from exc

        deadline = time.monotonic() + self.timeout_seconds
        emitted_delta = False
        turn_finished = False

        try:
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise LLMError(
                        f"`agy` timed out after {int(self.timeout_seconds)}s. "
                        "Tip: check `agy mcp list` for hanging MCP servers, or press [c] to copy to clipboard."
                    )

                try:
                    raw_line = q.get(timeout=min(0.5, remaining))
                except queue.Empty:
                    continue

                if raw_line is None:
                    if stderr_thread is not None:
                        stderr_thread.join(timeout=0.1)
                    err_tail = "".join(stderr_buf).strip()[:260]
                    raise LLMError(
                        f"`agy` exited unexpectedly (code={proc.poll()}). "
                        + (err_tail or "Check `agy` login or model name.")
                    )

                line = raw_line.strip()
                if not line:
                    continue
                try:
                    obj = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if not isinstance(obj, dict):
                    continue

                ev = obj.get("event")
                if ev == "init":
                    continue

                if ev == "step_update":
                    su = obj.get("step_update") or {}
                    if not isinstance(su, dict):
                        continue
                    stype = str(su.get("step_type") or "")
                    if stype == "agent_response":
                        delta = su.get("text_delta")
                        if isinstance(delta, str) and delta:
                            emitted_delta = True
                            yield delta
                    elif stype == "tool" and on_status is not None and su.get("state") == "ACTIVE":
                        tname = str(su.get("tool_name") or "tool")
                        on_status(f"[deep read-only: {tname}...]")
                    continue

                if ev == "result":
                    res = obj.get("result") or {}
                    if not isinstance(res, dict):
                        turn_finished = True
                        break
                    status = str(res.get("status") or "").upper()
                    if status and status != "SUCCESS":
                        err_msg = str(res.get("error") or f"status={status}")
                        raise LLMError(f"`agy` returned {status}: {err_msg}")
                    if not emitted_delta:
                        final_text = str(res.get("response") or "")
                        if final_text:
                            yield final_text
                    self.turns_sent += 1
                    turn_finished = True
                    break
        finally:
            if not turn_finished:
                with self._lock:
                    if self._proc is proc:
                        self._stop_current_locked()

    def close(self, *, clean_conversations: bool = True, detached_cleanup: bool = True) -> None:
        """Stop worker process and delete all ephemeral sidekick conversations."""
        with self._lock:
            self._closed = True
            reader = self._reader_thread
            self._stop_current_locked()
        if reader is not None and reader.is_alive():
            reader.join(timeout=0.3)
        with self._lock:
            ids = list(self.conversation_ids)
            self.conversation_ids.clear()
        if clean_conversations and ids:
            cleanup_agy_conversations(ids, detached=detached_cleanup)
