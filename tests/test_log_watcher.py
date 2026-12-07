"""Tests for incremental transcript.jsonl watcher."""

from __future__ import annotations

import json
from pathlib import Path

from ag_sidekick.capture.log_watcher import TranscriptWatcher


def test_transcript_watcher_incremental_tailing(tmp_path: Path) -> None:
    tr = tmp_path / "transcript.jsonl"
    capsule = tmp_path / "ag_capsule.md"

    tr.write_text(
        json.dumps({"type": "USER_INPUT", "content": "<USER_REQUEST>Fix auth</USER_REQUEST>"}) + "\n",
        encoding="utf-8",
    )

    watcher = TranscriptWatcher(workspace=tmp_path, transcript_path=tr, capsule_path=capsule)
    # Initial file has no PLANNER_RESPONSE yet
    assert watcher.poll_once() is None

    # Append a PLANNER_RESPONSE with ask_question
    ask_step = {
        "type": "PLANNER_RESPONSE",
        "tool_calls": [
            {
                "name": "ask_question",
                "args": {
                    "questions": json.dumps(
                        [
                            {
                                "question": "Use RS256 or HS256 for JWT?",
                                "options": ["RS256 (asymmetric)", "HS256 (symmetric)"],
                            }
                        ]
                    )
                },
            }
        ],
    }
    with tr.open("a", encoding="utf-8") as f:
        f.write(json.dumps(ask_step) + "\n")

    res = watcher.poll_once()
    assert res is not None
    assert "Use RS256 or HS256 for JWT?" in res.content
    assert "RS256 (asymmetric)" in res.content

    # Polling again with no new bytes returns None
    assert watcher.poll_once() is None


def test_transcript_watcher_handles_partial_line_writes(tmp_path: Path) -> None:
    tr = tmp_path / "transcript.jsonl"
    capsule = tmp_path / "ag_capsule.md"
    tr.write_text(
        json.dumps({"type": "USER_INPUT", "content": "<USER_REQUEST>Check queue</USER_REQUEST>"}) + "\n",
        encoding="utf-8",
    )

    watcher = TranscriptWatcher(workspace=tmp_path, transcript_path=tr, capsule_path=capsule)
    assert watcher.poll_once() is None

    full_line = json.dumps(
        {
            "type": "PLANNER_RESPONSE",
            "tool_calls": [
                {
                    "name": "ask_question",
                    "args": {"questions": [{"question": "Split write test?", "options": ["A", "B"]}]},
                }
            ],
        }
    ) + "\n"
    midpoint = len(full_line) // 2

    # Write first half WITHOUT newline -> watcher must wait and not advance past partial line
    with tr.open("a", encoding="utf-8") as f:
        f.write(full_line[:midpoint])
    assert watcher.poll_once() is None

    # Complete the line -> watcher must now parse the full JSONL line cleanly
    with tr.open("a", encoding="utf-8") as f:
        f.write(full_line[midpoint:])
    res = watcher.poll_once()
    assert res is not None
    assert "Split write test?" in res.content
