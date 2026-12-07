"""Tests for Phase 1 capsule builder: 4 blocks, <2500-word cap, atomic write, redaction."""

from __future__ import annotations

import json
from pathlib import Path

from ag_sidekick.capsule.builder import CapsuleInput, build_capsule, count_words
from ag_sidekick.capsule.transcript import discover_latest_transcript, extract_recent_trail
from ag_sidekick.config import load_config, save_default_model


def test_build_capsule_four_blocks_and_meta(tmp_path: Path) -> None:
    ws = tmp_path / "repo"
    ws.mkdir()
    src_file = ws / "worker.py"
    src_file.write_text("def process_job(job_id: str) -> None:\n    pass\n", encoding="utf-8")

    transcript = tmp_path / "transcript.jsonl"
    steps = [
        {"type": "USER_INPUT", "content": "<USER_REQUEST>Add retry backoff to worker.py</USER_REQUEST>"},
        {
            "type": "PLANNER_RESPONSE",
            "tool_calls": [
                {"name": "read_file", "args": {"Path": json.dumps(str(src_file))}},
                {"name": "run_command", "args": {"CommandLine": json.dumps("pytest -q")}},
            ],
        },
        {"type": "GENERIC", "status": "DONE", "content": "ok"},
        {"type": "GENERIC", "status": "DONE", "content": "Command exited with code 0"},
    ]
    transcript.write_text("\n".join(json.dumps(s) for s in steps) + "\n", encoding="utf-8")

    capsule_path = tmp_path / "ag_capsule.md"
    fake_gem = "".join(("AIza", "SySecretKey1234567890abcdef"))
    res = build_capsule(
        CapsuleInput(
            workspace=ws,
            event="PreToolUse:ask_question",
            question_text=(
                f"**Question:** Which retry policy for worker.py? (key={fake_gem})\n"
                "- **A.** Exponential backoff\n"
                "- **B.** Fixed interval"
            ),
            transcript_path=transcript,
            conversation_id="conv-123",
            model_name="gemini-test",
        ),
        capsule_path=capsule_path,
    )

    assert capsule_path.is_file()
    assert res.meta_path.is_file()
    assert res.word_count < 2500
    assert res.redaction_count >= 1
    assert fake_gem not in res.content
    assert "[REDACTED:GEMINI_KEY]" in res.content

    for heading in (
        "## 1. Active Question & Options",
        "## 2. Recent Agent Trail",
        "## 3. Targeted Code Context",
        "## 4. Architecture Graph Hook",
    ):
        assert heading in res.content

    assert "def process_job(job_id: str) -> None:" in res.content
    assert "read_file" in res.content
    assert "run_command" in res.content

    meta = json.loads(res.meta_path.read_text(encoding="utf-8"))
    assert meta["word_count"] == res.word_count
    assert meta["redaction_count"] == res.redaction_count
    assert meta["conversation_id"] == "conv-123"


def test_word_budget_strictly_under_2500(tmp_path: Path) -> None:
    ws = tmp_path / "bigrepo"
    ws.mkdir()
    for i in range(6):
        lines = [f"def func_{i}_{j}(alpha: int, beta: str) -> bool:\n    return True" for j in range(40)]
        (ws / f"mod_{i}.py").write_text("\n\n".join(lines), encoding="utf-8")

    huge_question = " ".join(["option_detail"] * 1800) + " mod_0.py mod_1.py mod_2.py mod_3.py mod_4.py mod_5.py"
    capsule_path = tmp_path / "ag_capsule.md"
    res = build_capsule(
        CapsuleInput(workspace=ws, event="test", question_text=huge_question),
        capsule_path=capsule_path,
        max_words=2400,
    )
    assert res.word_count <= 2400
    assert count_words(capsule_path.read_text(encoding="utf-8")) < 2500


def test_workspace_scoped_capsules_isolate_tabs(tmp_path: Path, monkeypatch) -> None:
    runtime = tmp_path / "runtime"
    runtime.mkdir()
    monkeypatch.setenv("XDG_RUNTIME_DIR", str(runtime))
    monkeypatch.delenv("AG_SIDEKICK_CAPSULE", raising=False)

    ws_a = tmp_path / "proj_a"
    ws_b = tmp_path / "proj_b"
    ws_a.mkdir()
    ws_b.mkdir()

    res_a = build_capsule(CapsuleInput(workspace=ws_a, event="test", question_text="Question from Project A"))
    res_b = build_capsule(CapsuleInput(workspace=ws_b, event="test", question_text="Question from Project B"))

    assert res_a.capsule_path != res_b.capsule_path
    assert "Question from Project A" in res_a.capsule_path.read_text(encoding="utf-8")
    assert "Question from Project B" in res_b.capsule_path.read_text(encoding="utf-8")
    # Global latest ag_capsule.md holds Project B (most recent)
    latest = runtime / "ag_capsule.md"
    assert latest.is_file()
    assert "Question from Project B" in latest.read_text(encoding="utf-8")


def test_discover_latest_transcript_isolates_workspaces_and_handles_view_file(tmp_path: Path, monkeypatch) -> None:
    brain = tmp_path / "brain"
    conv_a = brain / "conv-a" / ".system_generated" / "logs"
    conv_a.mkdir(parents=True)
    ws_a = tmp_path / "ws_alpha"
    ws_b = tmp_path / "ws_beta"
    ws_a.mkdir()
    ws_b.mkdir()

    tr_a = conv_a / "transcript.jsonl"
    tr_a.write_text(
        json.dumps({"type": "USER_INPUT", "content": f"Working in {ws_a}"}) + "\n",
        encoding="utf-8",
    )
    monkeypatch.setenv("AG_SIDEKICK_BRAIN_DIR", str(brain))

    assert discover_latest_transcript(ws_a) == tr_a
    # Must NOT leak ws_a's transcript when asking for ws_b!
    assert discover_latest_transcript(ws_b) is None
    assert discover_latest_transcript(None) == tr_a

    # view_file uses AbsolutePath in Antigravity Desktop/IDE
    steps = [
        {
            "type": "PLANNER_RESPONSE",
            "tool_calls": [
                {"name": "view_file", "args": {"AbsolutePath": str(ws_a / "engine.py")}},
            ],
        },
        {"type": "GENERIC", "status": "DONE", "content": "ok"},
    ]
    trail, files = extract_recent_trail(steps)
    assert any("engine.py" in entry for entry in trail)
    assert str(ws_a / "engine.py") in files


def test_config_priority_and_save_default_model_before_toml_sections(tmp_path: Path, monkeypatch) -> None:
    cfg_file = tmp_path / "config.toml"
    cfg_file.write_text(
        'capsule_path = "/from/toml.md"\n\n[ui]\ntheme = "dark"\n',
        encoding="utf-8",
    )
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    # Place config.toml in XDG_CONFIG_HOME/ag-sidekick/config.toml
    xdg_cfg = tmp_path / "ag-sidekick" / "config.toml"
    xdg_cfg.parent.mkdir(parents=True)
    xdg_cfg.write_text(cfg_file.read_text(encoding="utf-8"), encoding="utf-8")

    # Env var AG_SIDEKICK_CAPSULE must override config.toml's capsule_path
    env_cap = tmp_path / "from_env.md"
    monkeypatch.setenv("AG_SIDEKICK_CAPSULE", str(env_cap))
    loaded = load_config()
    assert loaded.capsule_path == env_cap
    assert loaded.capsule_explicit is True

    # save_default_model must insert BEFORE [ui] table so it stays top-level!
    save_default_model("gemini-4-neon-low", provider="agy", config_path=xdg_cfg)
    monkeypatch.delenv("AG_SIDEKICK_CAPSULE", raising=False)
    reloaded = load_config()
    assert reloaded.agy_model == "gemini-4-neon-low"
