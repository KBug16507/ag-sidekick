"""Tests for Phase 2 Mode A (Clipboard Handoff) & Mode B (LLM Streaming + Ephemeral TUI)."""

from __future__ import annotations

import io
import json
import os
from pathlib import Path
from unittest import mock

from ag_sidekick.capsule.builder import CapsuleInput, build_capsule
from ag_sidekick.config import SidekickConfig
from ag_sidekick.explain.clipboard_mode import run_copy_mode
from ag_sidekick.explain.llm import LLMError, _is_local_endpoint, stream_chat
from ag_sidekick.explain.tui import run_ask_tui
import pytest


def test_mode_a_copy_prompt_structure_and_redaction(tmp_path: Path, capsys) -> None:
    capsule = tmp_path / "ag_capsule.md"
    build_capsule(
        CapsuleInput(
            workspace=tmp_path,
            event="PreToolUse:ask_question",
            question_text="**Question:** Use Sync or Async queue?\n- **A.** Sync\n- **B.** Async",
        ),
        capsule_path=capsule,
    )
    # Inject a raw secret directly into the capsule file to prove Mode A's second-pass redaction works
    fake_gh = "_".join(("ghp", "1234567890abcdefghijklmnopqrstuvwx"))
    capsule.write_text(
        capsule.read_text(encoding="utf-8") + f"\nLEAK={fake_gh}\n",
        encoding="utf-8",
    )

    cfg = SidekickConfig(capsule_path=capsule, lang="vi")
    rc = run_copy_mode(cfg, to_stdout=True, notify=False, workspace=tmp_path)
    assert rc == 0

    out = capsys.readouterr().out
    assert "Phiên dịch viên Kiến trúc Phần mềm" in out
    assert "1. Dịch câu hỏi sang ngôn ngữ trực quan" in out
    assert "2. Phân tích từng phương án" in out
    assert "3. Đề xuất phương án an toàn / tối ưu nhất" in out
    assert "Use Sync or Async queue?" in out
    assert fake_gh[:14] not in out
    assert "[REDACTED:GITHUB_TOKEN]" in out


def test_mode_a_clipboard_and_notification_hooks(tmp_path: Path) -> None:
    capsule = tmp_path / "ag_capsule.md"
    build_capsule(
        CapsuleInput(workspace=tmp_path, event="test", question_text="Option A or B?"),
        capsule_path=capsule,
    )
    cfg = SidekickConfig(capsule_path=capsule, lang="vi")

    with (
        mock.patch("ag_sidekick.explain.clipboard_mode.copy_to_clipboard", return_value=(True, "mock-clipboard")) as m_clip,
        mock.patch("ag_sidekick.explain.clipboard_mode.send_notification", return_value=True) as m_notif,
    ):
        rc = run_copy_mode(cfg, to_stdout=False, notify=True, workspace=tmp_path)
        assert rc == 0
        m_clip.assert_called_once()
        m_notif.assert_called_once()


class _FakeSSEResponse(io.BytesIO):
    def __enter__(self) -> "_FakeSSEResponse":
        return self

    def __exit__(self, *_args: object) -> None:
        self.close()


def test_mode_b_gemini_and_openai_sse_streaming() -> None:
    gemini_sse = (
        b'data: {"candidates":[{"content":{"parts":[{"text":"Hello "}]}}]}\n\n'
        b'data: {"candidates":[{"content":{"parts":[{"text":"Gemini!"}]}}]}\n\n'
    )
    cfg_gem = SidekickConfig(provider="gemini", model="gemini-2.5-flash-lite", api_key="test-key")
    with mock.patch("urllib.request.urlopen", return_value=_FakeSSEResponse(gemini_sse)):
        chunks = list(stream_chat([{"role": "user", "content": "Explain"}], "sys", cfg_gem))
    assert "".join(chunks) == "Hello Gemini!"

    openai_sse = (
        b'data: {"choices":[{"delta":{"content":"Hi "}}]}\n\n'
        b'data: {"choices":[{"delta":{"content":"OpenAI!"}}]}\n\n'
        b"data: [DONE]\n\n"
    )
    cfg_oai = SidekickConfig(
        provider="openai",
        model="qwen2.5:7b",
        base_url="http://localhost:11434/v1",
        api_key="",
    )
    with mock.patch("urllib.request.urlopen", return_value=_FakeSSEResponse(openai_sse)):
        chunks2 = list(stream_chat([{"role": "user", "content": "Explain"}], "sys", cfg_oai))
    assert "".join(chunks2) == "Hi OpenAI!"


def test_mode_b_ephemeral_read_only_multi_turn_tui(tmp_path: Path, monkeypatch, capsys) -> None:
    capsule = tmp_path / "ag_capsule.md"
    build_capsule(
        CapsuleInput(workspace=tmp_path, event="test", question_text="Pick A or B?"),
        capsule_path=capsule,
    )
    before_files = sorted(p.name for p in tmp_path.iterdir())

    seen_turns: list[int] = []

    def fake_stream(messages: list[dict[str, str]], _sys: str, _cfg: SidekickConfig):
        seen_turns.append(len(messages))
        yield f"Reply for turn {len(messages)}"

    # Simulate 1 follow-up question followed by 'q' to exit
    monkeypatch.setattr("sys.stdin", io.StringIO("What about latency in B?\nq\n"))

    cfg = SidekickConfig(capsule_path=capsule, lang="vi", api_key="dummy-key")
    rc = run_ask_tui(cfg, auto_explain=True, workspace=tmp_path, stream_fn=fake_stream)
    assert rc == 0
    # Turn 1 (auto) has 1 user msg; Turn 2 (follow-up) has 3 msgs (user, assistant, user)
    assert seen_turns == [1, 3]
    out = capsys.readouterr().out
    assert "Reply for turn 1" in out
    assert "Reply for turn 3" in out
    assert "ephemeral side-channel memory cleared" in out

    # Strictly read-only: no extra files written to workspace
    after_files = sorted(p.name for p in tmp_path.iterdir())
    assert after_files == before_files


def test_mode_b_wait_first_empty_enter_deep_and_model_switch(tmp_path: Path, monkeypatch, capsys) -> None:
    capsule = tmp_path / "ag_capsule.md"
    build_capsule(
        CapsuleInput(workspace=tmp_path, event="test", question_text="Choose A or B?"),
        capsule_path=capsule,
    )

    calls: list[tuple[str, bool, str]] = []

    class _FakeAgySession:
        def __init__(self, *, workspace: Path, model: str, deep: bool = False, timeout_seconds: float = 60.0) -> None:
            self.model = model
            self.deep = deep
            self.turns_sent = 0
            self.closed = False

        def start_async(self) -> None:
            pass

        def switch(self, *, model: str | None = None, deep: bool | None = None, force: bool = False) -> None:
            if model is not None:
                self.model = model
            if deep is not None:
                self.deep = deep
            if force:
                self.turns_sent = 0

        def send_turn(self, prompt: str, *, on_status=None):
            calls.append((self.model, self.deep, prompt))
            self.turns_sent += 1
            yield f"Answer({self.model}, deep={self.deep})"

        def close(self, *, clean_conversations: bool = True, detached_cleanup: bool = True) -> None:
            self.closed = True

    # Sequence: empty Enter (auto-explain) -> /model gemini-4-neon-low -> /deep check file -> q
    monkeypatch.setattr("sys.stdin", io.StringIO("\n/model gemini-4-neon-low\n/deep check details\nq\n"))
    monkeypatch.setattr("shutil.which", lambda name: "/fake/bin/agy" if name == "agy" else None)

    cfg = SidekickConfig(
        capsule_path=capsule,
        provider="agy",
        agy_model="gemini-4-hydrogen-low",
        agy_deep_model="gemini-4-carbon-low",
        lang="vi",
    )
    rc = run_ask_tui(
        cfg,
        auto_explain=False,
        workspace=tmp_path,
        agy_session_factory=_FakeAgySession,
    )
    assert rc == 0
    assert len(calls) == 2
    assert calls[0][0] == "gemini-4-hydrogen-low" and calls[0][1] is False
    assert calls[1][0] == "gemini-4-carbon-low" and calls[1][1] is True
    out = capsys.readouterr().out
    assert "Đã đổi model sang `gemini-4-neon-low`" in out
    assert "Answer(gemini-4-hydrogen-low, deep=False)" in out
    assert "Answer(gemini-4-carbon-low, deep=True)" in out


def test_run_ask_tui_preserves_explicit_capsule_and_reload_resets_agy(tmp_path: Path, monkeypatch) -> None:
    # Seed a global capsule in isolated XDG_RUNTIME_DIR to ensure explicit capsule is NEVER clobbered.
    runtime_dir = Path(os.environ.get("XDG_RUNTIME_DIR") or tmp_path)
    global_cap = runtime_dir / "ag_capsule.md"
    global_cap.write_text("# GLOBAL SHOULD NOT BE USED\n", encoding="utf-8")

    explicit_cap = tmp_path / "custom_capsule.md"
    build_capsule(
        CapsuleInput(workspace=tmp_path, event="test", question_text="Explicit question A vs B?"),
        capsule_path=explicit_cap,
    )

    switch_calls: list[tuple[str | None, bool | None, bool]] = []
    prompts_seen: list[str] = []

    class _TrackingAgySession:
        def __init__(self, *, workspace: Path, model: str, deep: bool = False, timeout_seconds: float = 60.0) -> None:
            self.workspace = workspace
            self.model = model
            self.deep = deep
            self.turns_sent = 0

        def start_async(self) -> None:
            pass

        def switch(self, *, model: str | None = None, deep: bool | None = None, force: bool = False) -> None:
            switch_calls.append((model, deep, force))
            if force or model != self.model or deep != self.deep:
                self.turns_sent = 0
            if model is not None:
                self.model = model
            if deep is not None:
                self.deep = deep

        def send_turn(self, prompt: str, *, on_status=None):
            prompts_seen.append(prompt)
            self.turns_sent += 1
            yield "ok"

        def close(self, *, clean_conversations: bool = True, detached_cleanup: bool = True) -> None:
            pass

    monkeypatch.setattr("sys.stdin", io.StringIO("Turn 1?\n/reload\nTurn 2 after reload?\nq\n"))
    monkeypatch.setattr("shutil.which", lambda name: "/fake/bin/agy" if name == "agy" else None)

    cfg = SidekickConfig(capsule_path=explicit_cap, provider="agy", lang="vi")
    rc = run_ask_tui(cfg, auto_explain=False, workspace=tmp_path, agy_session_factory=_TrackingAgySession)
    assert rc == 0
    assert cfg.capsule_path == explicit_cap
    assert global_cap.read_text(encoding="utf-8") == "# GLOBAL SHOULD NOT BE USED\n"
    assert any(force for _, _, force in switch_calls)
    assert len(prompts_seen) == 2
    assert "Explicit question A vs B?" in prompts_seen[0]
    assert "=== CONTEXT CAPSULE ===" in prompts_seen[1]


def test_run_ask_tui_uses_meta_workspace_when_workspace_omitted(tmp_path: Path, monkeypatch) -> None:
    proj = tmp_path / "real_project"
    proj.mkdir()
    capsule = tmp_path / "ag_capsule.md"
    build_capsule(
        CapsuleInput(workspace=proj, event="test", question_text="Project question?"),
        capsule_path=capsule,
    )

    captured_ws: list[Path] = []

    class _CaptureWsSession:
        def __init__(self, *, workspace: Path, model: str, deep: bool = False, timeout_seconds: float = 60.0) -> None:
            captured_ws.append(workspace)
            self.turns_sent = 0

        def start_async(self) -> None:
            pass

        def switch(self, *, model: str | None = None, deep: bool | None = None, force: bool = False) -> None:
            pass

        def send_turn(self, prompt: str, *, on_status=None):
            yield "ok"

        def close(self, *, clean_conversations: bool = True, detached_cleanup: bool = True) -> None:
            pass

    monkeypatch.setattr("sys.stdin", io.StringIO("q\n"))
    monkeypatch.setattr("shutil.which", lambda name: "/fake/bin/agy" if name == "agy" else None)

    cfg = SidekickConfig(capsule_path=capsule, provider="agy", lang="vi")
    rc = run_ask_tui(cfg, auto_explain=False, workspace=None, agy_session_factory=_CaptureWsSession)
    assert rc == 0
    assert captured_ws == [proj.resolve()]


def test_llm_local_endpoint_and_error_guards() -> None:
    assert _is_local_endpoint("http://localhost:11434/v1") is True
    assert _is_local_endpoint("http://127.0.0.1:8080/v1") is True
    assert _is_local_endpoint("http://[::1]:11434/v1") is True
    assert _is_local_endpoint("https://notlocalhost.evil.com/v1") is False

    # Gemini model prefix normalization
    seen_urls: list[str] = []
    gemini_sse = b'data: {"candidates":[{"content":{"parts":[{"text":"ok"}]}}]}\n\n'

    def _fake_urlopen(req, timeout=45.0):
        seen_urls.append(req.full_url)
        return _FakeSSEResponse(gemini_sse)

    cfg_gem = SidekickConfig(provider="gemini", model="models/gemini-2.5-flash-lite", api_key="k")
    with mock.patch("urllib.request.urlopen", side_effect=_fake_urlopen):
        assert "".join(stream_chat([{"role": "user", "content": "hi"}], "sys", cfg_gem)) == "ok"
    assert "/models/gemini-2.5-flash-lite:streamGenerateContent" in seen_urls[0]
    assert "/models/models/" not in seen_urls[0]

    # TimeoutError is wrapped in LLMError
    with mock.patch("urllib.request.urlopen", side_effect=TimeoutError("timed out")):
        with pytest.raises(LLMError, match="stream error"):
            list(stream_chat([{"role": "user", "content": "hi"}], "sys", cfg_gem))

    # stream_chat rejects provider="agy" clearly
    cfg_agy = SidekickConfig(provider="agy")
    with mock.patch("shutil.which", return_value="/fake/bin/agy"):
        with pytest.raises(LLMError, match="AgyStreamSession"):
            list(stream_chat([{"role": "user", "content": "hi"}], "sys", cfg_agy))
