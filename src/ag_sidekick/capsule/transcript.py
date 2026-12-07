"""Antigravity transcript.jsonl tail parser and brain auto-discovery."""

from __future__ import annotations

import json
import os
import re
from pathlib import Path
from typing import Any

from ag_sidekick.platform.paths import get_antigravity_brain_dirs

ASK_TOOL_NAMES = frozenset({"ask_question", "ask_user", "request_user_input"})
_FILE_ARG_KEYS = ("Path", "path", "file_path", "TargetFile", "FilePath", "ScriptPath", "filepath", "AbsolutePath")
_CMD_ARG_KEYS = ("CommandLine", "command", "cmd")
_QUERY_ARG_KEYS = ("query", "Query", "pattern", "Pattern", "url", "Url")
_USER_REQ_RE = re.compile(r"<USER_REQUEST>\s*(.*?)\s*</USER_REQUEST>", re.DOTALL)
_EXIT_CODE_RE = re.compile(r"Command exited with code (\d+)")


def decode_arg_value(val: Any) -> Any:
    """Decode tool_call arg values that may be native JSON or JSON-encoded strings."""
    if not isinstance(val, str):
        return val
    stripped = val.strip()
    if not stripped:
        return ""
    if stripped[0] in ('"', "[", "{"):
        try:
            return json.loads(stripped)
        except Exception:
            return val
    return val


def is_subagent_transcript(transcript_path: Path | None) -> bool:
    """Return True if the transcript belongs to a subagent or swarm worker."""
    if not transcript_path or not transcript_path.is_file():
        return False
    try:
        with transcript_path.open("r", encoding="utf-8", errors="replace") as f:
            first_line = f.readline(16384).strip()
        if not first_line:
            return False
        step = json.loads(first_line)
        if not isinstance(step, dict):
            return False
        content = str(step.get("content") or "")
        return "<swarm_worker>" in content or "<SUBAGENT_TASK>" in content
    except Exception:
        return False


def read_tail_steps(transcript_path: Path | None, max_bytes: int = 131072) -> list[dict[str, Any]]:
    """Read the last `max_bytes` of a JSONL transcript and parse step dicts."""
    if not transcript_path or not transcript_path.is_file():
        return []
    try:
        size = transcript_path.stat().st_size
        with transcript_path.open("rb") as f:
            if size > max_bytes:
                f.seek(size - max_bytes)
                f.readline()  # discard partial first line
            raw = f.read().decode("utf-8", errors="replace")
    except Exception:
        return []

    steps: list[dict[str, Any]] = []
    for line in raw.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            obj = json.loads(line)
            if isinstance(obj, dict):
                steps.append(obj)
        except Exception:
            continue
    return steps


def format_ask_question_payload(args: dict[str, Any] | None) -> str:
    """Format an ask_question tool call payload verbatim with A/B/C option labels."""
    if not isinstance(args, dict):
        return ""

    raw_questions = decode_arg_value(args.get("questions"))
    blocks: list[str] = []

    if isinstance(raw_questions, list) and raw_questions:
        for idx, item in enumerate(raw_questions, start=1):
            if not isinstance(item, dict):
                continue
            q_text = str(item.get("question") or "").strip()
            options = item.get("options") or []
            multi = bool(item.get("is_multi_select"))
            if not q_text and not options:
                continue

            prefix = f"**Q{idx}:** " if len(raw_questions) > 1 else "**Question:** "
            tag = " _(multi-select)_" if multi else ""
            lines = [f"{prefix}{q_text}{tag}"]

            if isinstance(options, list):
                for opt_idx, opt in enumerate(options):
                    letter = chr(ord("A") + opt_idx) if opt_idx < 26 else str(opt_idx + 1)
                    opt_text = str(opt).strip()
                    if opt_text:
                        lines.append(f"- **{letter}.** {opt_text}")
            blocks.append("\n".join(lines))
    else:
        # Fallback for single-question or alternate tool schemas
        single_q = decode_arg_value(args.get("question") or args.get("prompt") or args.get("message"))
        if single_q:
            lines = [f"**Question:** {str(single_q).strip()}"]
            opts = decode_arg_value(args.get("options"))
            if isinstance(opts, list):
                for opt_idx, opt in enumerate(opts):
                    letter = chr(ord("A") + opt_idx) if opt_idx < 26 else str(opt_idx + 1)
                    lines.append(f"- **{letter}.** {str(opt).strip()}")
            blocks.append("\n".join(lines))

    return "\n\n".join(blocks).strip()


def extract_active_question_from_steps(steps: list[dict[str, Any]]) -> tuple[str, str]:
    """Extract the most recent question or assistant message from transcript steps.

    Returns (text, source_kind) where source_kind is 'ask_question',
    'assistant_message', or 'none'.
    """
    for step in reversed(steps):
        if step.get("type") != "PLANNER_RESPONSE":
            continue
        calls = step.get("tool_calls") or []
        if isinstance(calls, list):
            for call in reversed(calls):
                if not isinstance(call, dict):
                    continue
                if str(call.get("name") or "").lower() in ASK_TOOL_NAMES:
                    formatted = format_ask_question_payload(call.get("args"))
                    if formatted:
                        return formatted, "ask_question"
        content = str(step.get("content") or "").strip()
        if content:
            return content, "assistant_message"
    return "", "none"


def _summarize_tool_call(name: str, args: dict[str, Any], result_hint: str = "") -> tuple[str, list[str]]:
    touched_files: list[str] = []
    detail = ""

    for key in _FILE_ARG_KEYS:
        if key in args:
            val = decode_arg_value(args[key])
            if isinstance(val, str) and val.strip():
                file_path = val.strip()
                touched_files.append(file_path)
                start = decode_arg_value(args.get("StartLine"))
                end = decode_arg_value(args.get("EndLine"))
                if start and end:
                    detail = f"`{file_path}` (L{start}-L{end})"
                else:
                    detail = f"`{file_path}`"
                break

    if not detail:
        for key in _CMD_ARG_KEYS:
            if key in args:
                val = decode_arg_value(args[key])
                if isinstance(val, str) and val.strip():
                    cmd_clean = " ".join(val.strip().split())
                    if len(cmd_clean) > 100:
                        cmd_clean = cmd_clean[:97].rstrip() + "..."
                    detail = f"`{cmd_clean}`"
                    break

    if not detail:
        for key in _QUERY_ARG_KEYS:
            if key in args:
                val = decode_arg_value(args[key])
                if isinstance(val, str) and val.strip():
                    q_clean = " ".join(val.strip().split())
                    if len(q_clean) > 90:
                        q_clean = q_clean[:87].rstrip() + "..."
                    detail = f"`{q_clean}`"
                    break

    if not detail and args:
        keys_preview = ", ".join(list(args.keys())[:3])
        detail = f"({keys_preview})"

    suffix = f" -> {result_hint}" if result_hint else ""
    line = f"- `{name}`: {detail}{suffix}" if detail else f"- `{name}`{suffix}"
    return line, touched_files


def _extract_result_hint(step: dict[str, Any]) -> str:
    content = str(step.get("content") or "")
    m = _EXIT_CODE_RE.search(content)
    if m:
        return f"exit {m.group(1)}"
    status = str(step.get("status") or "").upper()
    if status and status != "DONE":
        return status.lower()
    return ""


def extract_recent_trail(steps: list[dict[str, Any]], limit: int = 5) -> tuple[list[str], list[str]]:
    """Extract the 3-5 most recent non-ask tool calls and touched file paths."""
    trail_entries: list[str] = []
    touched_files: list[str] = []
    seen_files: set[str] = set()

    total = len(steps)
    for idx in range(total - 1, -1, -1):
        step = steps[idx]
        if step.get("type") != "PLANNER_RESPONSE":
            continue
        calls = step.get("tool_calls") or []
        if not isinstance(calls, list) or not calls:
            continue

        # Collect following GENERIC result steps corresponding to this batch of tool calls.
        generic_results: list[dict[str, Any]] = []
        j = idx + 1
        while j < total and steps[j].get("type") == "GENERIC":
            generic_results.append(steps[j])
            j += 1

        for c_idx in range(len(calls) - 1, -1, -1):
            call = calls[c_idx]
            if not isinstance(call, dict):
                continue
            name = str(call.get("name") or "").strip()
            if not name or name.lower() in ASK_TOOL_NAMES:
                continue
            args = call.get("args") if isinstance(call.get("args"), dict) else {}
            hint = _extract_result_hint(generic_results[c_idx]) if c_idx < len(generic_results) else ""
            line, files = _summarize_tool_call(name, args, hint)
            trail_entries.append(line)
            for fpath in files:
                if fpath not in seen_files:
                    seen_files.add(fpath)
                    touched_files.append(fpath)
            if len(trail_entries) >= limit:
                break
        if len(trail_entries) >= limit:
            break

    trail_entries.reverse()
    return trail_entries, touched_files


def extract_last_user_request(steps: list[dict[str, Any]]) -> str:
    """Return a concise preview of the most recent user input in the transcript."""
    for step in reversed(steps):
        if step.get("type") == "USER_INPUT":
            raw = str(step.get("content") or "")
            m = _USER_REQ_RE.search(raw)
            text = " ".join((m.group(1) if m else raw).split())
            if text:
                return text[:220] + ("..." if len(text) > 220 else "")
    return ""


def _read_head_and_tail(path: Path, head_bytes: int = 16384, tail_bytes: int = 32768) -> str:
    """Read bounded head + tail chunks from a transcript without loading multi-MB files into RAM."""
    try:
        size = path.stat().st_size
        with path.open("rb") as f:
            if size <= head_bytes + tail_bytes:
                return f.read().decode("utf-8", errors="ignore")
            head = f.read(head_bytes)
            f.seek(max(0, size - tail_bytes))
            tail = f.read(tail_bytes)
        return (head + b"\n" + tail).decode("utf-8", errors="ignore")
    except OSError:
        return ""


def discover_latest_transcript(
    workspace: Path | None = None,
    *,
    scan_limit: int = 25,
    allow_fallback: bool = False,
) -> Path | None:
    """Find the most recent non-subagent Antigravity transcript.jsonl."""
    candidates: list[tuple[float, Path]] = []
    for brain_dir in get_antigravity_brain_dirs():
        try:
            with os.scandir(brain_dir) as it:
                for entry in it:
                    if not entry.is_dir():
                        continue
                    tr = Path(entry.path) / ".system_generated" / "logs" / "transcript.jsonl"
                    try:
                        st = tr.stat()
                        candidates.append((st.st_mtime, tr))
                    except OSError:
                        continue
        except OSError:
            continue

    if not candidates:
        return None

    candidates.sort(key=lambda item: item[0], reverse=True)
    ws_needles: list[str] = []
    if workspace is not None:
        ws_str = str(workspace.resolve())
        for variant in (ws_str, ws_str.replace("\\", "\\\\"), ws_str.replace("\\", "/")):
            if variant and variant not in ws_needles:
                ws_needles.append(variant)

    fallback: Path | None = None

    for _, tr_path in candidates[:scan_limit]:
        if is_subagent_transcript(tr_path):
            continue
        if fallback is None:
            fallback = tr_path
        if not ws_needles:
            return tr_path
        sample = _read_head_and_tail(tr_path)
        if any(needle in sample for needle in ws_needles):
            return tr_path

    return fallback if allow_fallback else None
