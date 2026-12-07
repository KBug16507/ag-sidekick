"""Tests for Antigravity lifecycle hook handler (PreToolUse & Stop contracts)."""

from __future__ import annotations

import json
from pathlib import Path

from ag_sidekick.capture.hook_handler import handle_hook_payload


def test_pretooluse_ask_question_native_and_stringified(tmp_path: Path) -> None:
    capsule = tmp_path / "ag_capsule.md"
    payload = {
        "hookEventName": "PreToolUse",
        "cwd": str(tmp_path),
        "conversationId": "conv-001",
        "modelName": "auto",
        "toolCall": {
            "id": "toolu_01",
            "name": "ask_question",
            "args": {
                "questions": [
                    {
                        "question": "Choose database migration strategy?",
                        "options": ["(Recommended) Alembic auto", "Manual SQL scripts"],
                        "is_multi_select": False,
                    }
                ]
            },
        },
    }
    resp = handle_hook_payload(payload, capsule_path=capsule)
    assert resp == {"decision": "allow"}
    content = capsule.read_text(encoding="utf-8")
    assert "Choose database migration strategy?" in content
    assert "**A.** (Recommended) Alembic auto" in content
    assert "**B.** Manual SQL scripts" in content

    # Also test JSON-encoded string args (as seen in transcript.jsonl)
    payload["toolCall"]["args"]["questions"] = json.dumps(
        [{"question": "Use Redis or SQLite?", "options": ["Redis", "SQLite"], "is_multi_select": True}]
    )
    resp2 = handle_hook_payload(payload, capsule_path=capsule)
    assert resp2 == {"decision": "allow"}
    content2 = capsule.read_text(encoding="utf-8")
    assert "Use Redis or SQLite?" in content2
    assert "multi-select" in content2


def test_stop_hook_updates_on_normal_turn_and_skips_subagents(tmp_path: Path) -> None:
    capsule = tmp_path / "ag_capsule.md"
    tr = tmp_path / "transcript.jsonl"
    tr.write_text(
        json.dumps({"type": "USER_INPUT", "content": "<USER_REQUEST>Review cache layer</USER_REQUEST>"})
        + "\n"
        + json.dumps({"type": "PLANNER_RESPONSE", "content": "Should we enable LRU eviction now?"})
        + "\n",
        encoding="utf-8",
    )

    resp = handle_hook_payload(
        {
            "hookEventName": "Stop",
            "terminationReason": "NO_TOOL_CALL",
            "fullyIdle": True,
            "cwd": str(tmp_path),
            "transcriptPath": str(tr),
        },
        capsule_path=capsule,
    )
    assert resp == {"decision": "stop"}
    assert "Should we enable LRU eviction now?" in capsule.read_text(encoding="utf-8")

    # Subagent Stop must NOT overwrite the main user's capsule
    sub_tr = tmp_path / "sub_transcript.jsonl"
    sub_tr.write_text(
        json.dumps({"type": "USER_INPUT", "content": "<SUBAGENT_TASK>Explore files</SUBAGENT_TASK>"})
        + "\n"
        + json.dumps({"type": "PLANNER_RESPONSE", "content": "SUBAGENT_SHOULD_NOT_OVERWRITE"})
        + "\n",
        encoding="utf-8",
    )
    resp_sub = handle_hook_payload(
        {
            "hookEventName": "Stop",
            "terminationReason": "NO_TOOL_CALL",
            "fullyIdle": True,
            "cwd": str(tmp_path),
            "transcriptPath": str(sub_tr),
        },
        capsule_path=capsule,
    )
    assert resp_sub == {"decision": "stop"}
    assert "SUBAGENT_SHOULD_NOT_OVERWRITE" not in capsule.read_text(encoding="utf-8")
    assert "Should we enable LRU eviction now?" in capsule.read_text(encoding="utf-8")

    # USER_CANCELED and fullyIdle=False also must not overwrite
    resp_cancel = handle_hook_payload(
        {
            "hookEventName": "Stop",
            "terminationReason": "USER_CANCELED",
            "cwd": str(tmp_path),
            "transcriptPath": str(tr),
        },
        capsule_path=capsule,
    )
    assert resp_cancel == {"decision": "stop"}


def test_internal_loop_guard_skips_capsule_write(tmp_path: Path, monkeypatch) -> None:
    capsule = tmp_path / "ag_capsule.md"
    monkeypatch.setenv("AG_SIDEKICK_INTERNAL", "1")
    resp_pre = handle_hook_payload(
        {
            "hookEventName": "PreToolUse",
            "cwd": str(tmp_path),
            "toolCall": {"name": "ask_question", "args": {"questions": [{"question": "Should not write"}]}},
        },
        capsule_path=capsule,
    )
    assert resp_pre == {"decision": "allow"}
    assert not capsule.exists()

    resp_stop = handle_hook_payload(
        {"hookEventName": "Stop", "terminationReason": "NO_TOOL_CALL", "cwd": str(tmp_path)},
        capsule_path=capsule,
    )
    assert resp_stop == {"decision": "stop"}
    assert not capsule.exists()
