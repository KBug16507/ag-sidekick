"""Tests for the persistent pre-warmed `agy` stream-json backend."""

from __future__ import annotations

import io
import json
import time
from pathlib import Path
from unittest import mock

import pytest

from ag_sidekick.explain.agy_backend import (
    AgyStreamSession,
    build_agy_settings,
    parse_agy_models_output,
)
from ag_sidekick.explain.llm import LLMError


def test_build_agy_settings_read_only_policies() -> None:
    fast = json.loads(build_agy_settings(deep=False))
    assert fast["notifications"] is False
    assert "write_file(*)" in fast["permissions"]["deny"]
    assert "command(*)" in fast["permissions"]["deny"]
    assert "read_file(*)" in fast["permissions"]["deny"]
    assert "mcp(*)" in fast["permissions"]["deny"]

    deep = json.loads(build_agy_settings(deep=True))
    assert deep["notifications"] is False
    assert "read_file(*)" in deep["permissions"]["allow"]
    assert "write_file(*)" in deep["permissions"]["deny"]
    assert "command(*)" in deep["permissions"]["deny"]
    assert "mcp(*)" in deep["permissions"]["deny"]


def test_parse_agy_models_output() -> None:
    sample = (
        "Fetching available models...\n"
        "gemini-4-hydrogen-low\tGemini 4 Hydrogen (Low)\n"
        "gemini-4-carbon-low\tGemini 4 Carbon (Low)\n"
        "claude-sonnet-5-5-low\tClaude Sonnet 5.5 (Low)\n"
    )
    parsed = parse_agy_models_output(sample)
    assert parsed == [
        ("gemini-4-hydrogen-low", "Gemini 4 Hydrogen (Low)"),
        ("gemini-4-carbon-low", "Gemini 4 Carbon (Low)"),
        ("claude-sonnet-5-5-low", "Claude Sonnet 5.5 (Low)"),
    ]


class _FakeAgyProc:
    def __init__(self, lines: list[str], stderr_text: str = "") -> None:
        self.stdin = io.StringIO()
        self.stdout = io.StringIO("\n".join(lines) + ("\n" if lines else ""))
        self.stderr = io.StringIO(stderr_text)
        self._rc: int | None = None

    def poll(self) -> int | None:
        return self._rc

    def wait(self, timeout: float | None = None) -> int:
        self._rc = 0
        return 0

    def terminate(self) -> None:
        self._rc = 0

    def kill(self) -> None:
        self._rc = -9


def test_agy_stream_session_multi_turn_and_cleanup(tmp_path: Path) -> None:
    events = [
        json.dumps({"event": "init", "conversation_id": "conv-ephemeral-1", "init": {"model": "gemini-4-hydrogen-low"}}),
        json.dumps(
            {
                "event": "step_update",
                "step_update": {
                    "conversation_id": "conv-ephemeral-1",
                    "step_type": "agent_response",
                    "state": "ACTIVE",
                    "text_delta": "Hello ",
                },
            }
        ),
        json.dumps(
            {
                "event": "step_update",
                "step_update": {
                    "conversation_id": "conv-ephemeral-1",
                    "step_type": "agent_response",
                    "state": "DONE",
                    "text_delta": "world!",
                },
            }
        ),
        json.dumps(
            {
                "event": "result",
                "result": {
                    "conversation_id": "conv-ephemeral-1",
                    "status": "SUCCESS",
                    "response": "Hello world!",
                },
            }
        ),
    ]
    fake_proc = _FakeAgyProc(events)

    with (
        mock.patch("shutil.which", return_value="/fake/bin/agy"),
        mock.patch("subprocess.Popen", return_value=fake_proc) as m_popen,
        mock.patch("ag_sidekick.explain.agy_backend.cleanup_agy_conversations") as m_clean,
    ):
        session = AgyStreamSession(workspace=tmp_path, model="gemini-4-hydrogen-low", deep=False)
        chunks = list(session.send_turn("Explain A vs B"))
        assert "".join(chunks) == "Hello world!"
        assert session.conversation_ids == ["conv-ephemeral-1"]
        assert session.turns_sent == 1

        # Verify AG_SIDEKICK_INTERNAL=1 was passed in subprocess env
        popen_env = m_popen.call_args.kwargs["env"]
        assert popen_env["AG_SIDEKICK_INTERNAL"] == "1"

        session.close(clean_conversations=True, detached_cleanup=True)
        m_clean.assert_called_once_with(["conv-ephemeral-1"], detached=True)


def test_agy_prewarm_init_captured_and_cleaned_without_turn(tmp_path: Path) -> None:
    events = [
        json.dumps({"event": "init", "conversation_id": "conv-prewarm-only", "init": {"model": "gemini-4-hydrogen-low"}}),
    ]
    fake_proc = _FakeAgyProc(events)

    with (
        mock.patch("shutil.which", return_value="/fake/bin/agy"),
        mock.patch("subprocess.Popen", return_value=fake_proc),
        mock.patch("ag_sidekick.explain.agy_backend.cleanup_agy_conversations") as m_clean,
    ):
        session = AgyStreamSession(workspace=tmp_path, model="gemini-4-hydrogen-low", deep=False)
        session.start_async()
        # Wait briefly for background pre-warm thread to spawn & read init event
        deadline = time.monotonic() + 2.0
        while not session.is_ready and time.monotonic() < deadline:
            time.sleep(0.01)
        assert session.is_ready is True
        assert session.conversation_ids == ["conv-prewarm-only"]

        session.close(clean_conversations=True, detached_cleanup=True)
        m_clean.assert_called_once_with(["conv-prewarm-only"], detached=True)


def test_agy_force_switch_interrupted_turn_and_stderr_drain(tmp_path: Path) -> None:
    events_1 = [
        json.dumps({"event": "init", "conversation_id": "conv-1"}),
        json.dumps({"event": "step_update", "step_update": {"step_type": "agent_response", "text_delta": "part1"}}),
        json.dumps({"event": "step_update", "step_update": {"step_type": "agent_response", "text_delta": "part2"}}),
    ]
    proc_1 = _FakeAgyProc(events_1)
    proc_2 = _FakeAgyProc([], stderr_text="fatal: auth expired\n" * 5)

    with (
        mock.patch("shutil.which", return_value="/fake/bin/agy"),
        mock.patch("subprocess.Popen", side_effect=[proc_1, proc_2]),
        mock.patch("ag_sidekick.explain.agy_backend.cleanup_agy_conversations"),
    ):
        session = AgyStreamSession(workspace=tmp_path, model="gemini-4-hydrogen-low", deep=False)
        gen = session.send_turn("hello")
        assert next(gen) == "part1"
        # Aborting the generator mid-turn must stop the worker cleanly so next turn starts fresh.
        gen.close()
        assert session._proc is None

        # Next turn spawns proc_2 which exits immediately with stderr tail captured cleanly.
        with pytest.raises(LLMError, match="fatal: auth expired"):
            list(session.send_turn("second"))

        # switch(force=True) resets even when model and deep are unchanged.
        session.switch(model="gemini-4-hydrogen-low", deep=False, force=True)
        session.close(clean_conversations=False)
