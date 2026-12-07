"""Lightweight incremental transcript.jsonl watcher for Antigravity CLI & Desktop."""

from __future__ import annotations

import json
import sys
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Callable

from ag_sidekick.capsule.builder import CapsuleInput, CapsuleResult, build_capsule
from ag_sidekick.capsule.transcript import (
    ASK_TOOL_NAMES,
    discover_latest_transcript,
    extract_active_question_from_steps,
    format_ask_question_payload,
    is_subagent_transcript,
    read_tail_steps,
)
from ag_sidekick.platform.paths import get_workspace_capsule_path


@dataclass(slots=True)
class _FileCursor:
    path: Path
    inode: int
    offset: int


class TranscriptWatcher:
    """Incrementally tails the active Antigravity transcript.jsonl with near-zero CPU."""

    def __init__(
        self,
        *,
        workspace: Path | None = None,
        transcript_path: Path | None = None,
        capsule_path: Path | None = None,
        max_words: int = 2400,
        on_capsule: Callable[[CapsuleResult], None] | None = None,
    ) -> None:
        self.workspace = workspace or Path.cwd()
        self.fixed_transcript = transcript_path
        self._explicit_capsule_path = capsule_path
        self.capsule_path = (
            capsule_path if capsule_path is not None else get_workspace_capsule_path(self.workspace)
        )
        self.max_words = max_words
        self.on_capsule = on_capsule
        self._cursor: _FileCursor | None = None

    @staticmethod
    def _complete_line_end_offset(path: Path, size: int) -> int:
        """Return byte offset right after the last newline so partial trailing lines are re-read."""
        if size <= 0:
            return 0
        try:
            tail_len = min(size, 65536)
            with path.open("rb") as f:
                f.seek(size - tail_len)
                tail = f.read(tail_len)
            if tail.endswith(b"\n"):
                return size
            last_nl = tail.rfind(b"\n")
            if last_nl == -1:
                return 0 if tail_len == size else size - tail_len
            return (size - tail_len) + last_nl + 1
        except OSError:
            return size

    def _active_transcript(self) -> Path | None:
        if self.fixed_transcript is not None:
            return self.fixed_transcript if self.fixed_transcript.is_file() else None
        return discover_latest_transcript(self.workspace)

    def _emit_capsule(self, transcript: Path, event: str, question_text: str) -> CapsuleResult:
        conv_id = ""
        try:
            # .../<conv_id>/.system_generated/logs/transcript.jsonl
            conv_id = transcript.parents[2].name
        except IndexError:
            pass
        result = build_capsule(
            CapsuleInput(
                workspace=self.workspace,
                event=event,
                question_text=question_text,
                transcript_path=transcript,
                conversation_id=conv_id,
            ),
            capsule_path=self._explicit_capsule_path,
            max_words=self.max_words,
        )
        if self.on_capsule:
            self.on_capsule(result)
        return result

    def poll_once(self, *, build_if_new_file: bool = True) -> CapsuleResult | None:
        """Check for newly appended PLANNER_RESPONSE triggers and rebuild capsule if found."""
        transcript = self._active_transcript()
        if transcript is None or not transcript.is_file():
            return None
        if is_subagent_transcript(transcript):
            return None

        try:
            st = transcript.stat()
        except OSError:
            return None

        inode = getattr(st, "st_ino", 0)
        size = st.st_size

        # First time seeing this file (or rotated/truncated)
        if (
            self._cursor is None
            or self._cursor.path != transcript
            or self._cursor.inode != inode
            or size < self._cursor.offset
        ):
            init_offset = self._complete_line_end_offset(transcript, size)
            self._cursor = _FileCursor(path=transcript, inode=inode, offset=init_offset)
            if not build_if_new_file:
                return None
            steps = read_tail_steps(transcript)
            q_text, kind = extract_active_question_from_steps(steps)
            if q_text:
                return self._emit_capsule(transcript, f"watch:{kind}", q_text)
            return None

        if size == self._cursor.offset:
            return None

        # Read only newly appended complete newline-terminated lines
        try:
            with transcript.open("rb") as f:
                f.seek(self._cursor.offset)
                chunk = f.read(size - self._cursor.offset)
        except OSError:
            return None

        last_nl = chunk.rfind(b"\n")
        if last_nl == -1:
            return None

        complete = chunk[: last_nl + 1]
        self._cursor.offset += len(complete)
        decoded = complete.decode("utf-8", errors="replace")

        latest_trigger: tuple[str, str] | None = None
        for line in decoded.splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                step = json.loads(line)
            except Exception:
                continue
            if not isinstance(step, dict) or step.get("type") != "PLANNER_RESPONSE":
                continue

            calls = step.get("tool_calls") or []
            if isinstance(calls, list):
                for call in calls:
                    if isinstance(call, dict) and str(call.get("name") or "").lower() in ASK_TOOL_NAMES:
                        formatted = format_ask_question_payload(call.get("args"))
                        if formatted:
                            latest_trigger = ("watch:ask_question", formatted)

            if latest_trigger is None and not calls:
                content = str(step.get("content") or "").strip()
                if content:
                    latest_trigger = ("watch:assistant_message", content)

        if latest_trigger is not None:
            event, q_text = latest_trigger
            return self._emit_capsule(transcript, event, q_text)
        return None


def watch_loop(
    *,
    workspace: Path | None = None,
    transcript_path: Path | None = None,
    capsule_path: Path | None = None,
    interval: float = 0.5,
    once: bool = False,
    max_words: int = 2400,
) -> int:
    """Run the incremental transcript watcher until interrupted (or once)."""

    def _log_result(res: CapsuleResult) -> None:
        sys.stderr.write(
            f"[ag-sidekick] capsule updated ({res.word_count}w, {res.build_ms:.1f}ms, "
            f"redacted={res.redaction_count}) -> {res.capsule_path}\n"
        )
        sys.stderr.flush()

    watcher = TranscriptWatcher(
        workspace=workspace,
        transcript_path=transcript_path,
        capsule_path=capsule_path,
        max_words=max_words,
        on_capsule=_log_result,
    )

    if once:
        res = watcher.poll_once(build_if_new_file=True)
        if res is None:
            sys.stderr.write("[ag-sidekick] no active Antigravity transcript found.\n")
            return 1
        return 0

    sys.stderr.write(
        f"[ag-sidekick] watching Antigravity transcripts (interval={interval}s, "
        f"capsule={watcher.capsule_path}) — Ctrl+C to stop\n"
    )
    sys.stderr.flush()

    try:
        watcher.poll_once(build_if_new_file=True)
        while True:
            time.sleep(max(0.1, interval))
            watcher.poll_once(build_if_new_file=True)
    except KeyboardInterrupt:
        sys.stderr.write("\n[ag-sidekick] watcher stopped.\n")
        return 0
