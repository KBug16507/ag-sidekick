"""Antigravity lifecycle hook handler (PreToolUse: ask_question & Stop).

Strictly follows Antigravity's hooks.json stdin/stdout JSON contract:
- Never prints logs or debug output to stdout.
- Fails open on any unexpected error so Antigravity is never blocked.
- Runs in <100ms using pure Python stdlib.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path
from typing import Any

from ag_sidekick.capsule.builder import CapsuleInput, build_capsule
from ag_sidekick.capsule.transcript import (
    extract_active_question_from_steps,
    format_ask_question_payload,
    is_subagent_transcript,
    read_tail_steps,
)


def _resolve_workspace(payload: dict[str, Any]) -> Path:
    cwd = str(payload.get("cwd") or "").strip()
    if cwd:
        p = Path(cwd)
        if p.exists():
            return p
    ws_paths = payload.get("workspacePaths") or []
    if isinstance(ws_paths, list):
        for raw in ws_paths:
            if isinstance(raw, str) and raw.strip():
                p = Path(raw.strip())
                if p.exists():
                    return p
    return Path.cwd()


def _resolve_transcript(payload: dict[str, Any]) -> Path | None:
    raw = str(payload.get("transcriptPath") or "").strip()
    if not raw:
        return None
    p = Path(raw)
    return p if p.is_file() else None


def handle_hook_payload(
    payload: dict[str, Any],
    *,
    capsule_path: Path | None = None,
) -> dict[str, Any]:
    """Process one Antigravity hook JSON payload and return the stdout response dict."""
    event = str(payload.get("hookEventName") or "").strip()

    # Loop guard: never let ag-sidekick's own internal `agy` worker overwrite the user's capsule.
    if os.environ.get("AG_SIDEKICK_INTERNAL") == "1":
        if event == "PreToolUse":
            return {"decision": "allow"}
        if event == "Stop":
            return {"decision": "stop"}
        return {}

    workspace = _resolve_workspace(payload)
    transcript_path = _resolve_transcript(payload)
    conv_id = str(payload.get("conversationId") or "").strip()
    model_name = str(payload.get("modelName") or "").strip()
    last_user = str(payload.get("lastUserInput") or "").strip()
    target_capsule = capsule_path

    if event == "PreToolUse":
        tool_call = payload.get("toolCall") if isinstance(payload.get("toolCall"), dict) else {}
        tool_name = str(tool_call.get("name") or "ask_question")
        args = tool_call.get("args") if isinstance(tool_call.get("args"), dict) else {}
        question_text = format_ask_question_payload(args)

        build_capsule(
            CapsuleInput(
                workspace=workspace,
                event=f"PreToolUse:{tool_name}",
                question_text=question_text,
                transcript_path=transcript_path,
                conversation_id=conv_id,
                model_name=model_name,
                last_user_input=last_user,
            ),
            capsule_path=target_capsule,
        )
        return {"decision": "allow"}

    if event == "Stop":
        reason = str(payload.get("terminationReason") or "").strip()
        if reason == "USER_CANCELED":
            return {"decision": "stop"}
        if payload.get("fullyIdle") is False:
            return {"decision": "stop"}
        if is_subagent_transcript(transcript_path):
            return {"decision": "stop"}

        question_text = ""
        if reason == "ERROR":
            err_msg = str(payload.get("error") or "").strip()
            if err_msg:
                question_text = f"**Agent stopped with error:**\n\n{err_msg}"

        if not question_text and transcript_path is not None:
            steps = read_tail_steps(transcript_path)
            question_text, _ = extract_active_question_from_steps(steps)

        if question_text:
            build_capsule(
                CapsuleInput(
                    workspace=workspace,
                    event=f"Stop:{reason or 'NO_TOOL_CALL'}",
                    question_text=question_text,
                    transcript_path=transcript_path,
                    conversation_id=conv_id,
                    model_name=model_name,
                    last_user_input=last_user,
                ),
                capsule_path=target_capsule,
            )
        return {"decision": "stop"}

    return {}


def main() -> int:
    """Read Antigravity hook JSON from stdin, build capsule, emit JSON on stdout."""
    payload: dict[str, Any] = {}
    try:
        raw = sys.stdin.read()
        if raw.strip():
            parsed = json.loads(raw)
            if isinstance(parsed, dict):
                payload = parsed
    except Exception:
        payload = {}

    try:
        response = handle_hook_payload(payload)
    except Exception:
        # Fail-open: never block Antigravity if capsule extraction encounters an error.
        event = str(payload.get("hookEventName") or "")
        if event == "PreToolUse":
            response = {"decision": "allow"}
        elif event == "Stop":
            response = {"decision": "stop"}
        else:
            response = {}

    sys.stdout.write(json.dumps(response, ensure_ascii=False) + "\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
