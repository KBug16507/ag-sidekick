"""Tests for CLI subcommands: status, build, copy --stdout, install-hooks."""

from __future__ import annotations

import json
from pathlib import Path

from ag_sidekick.cli import HOOK_ENTRY_KEY, main


def test_cli_build_status_and_copy_stdout(tmp_path: Path, capsys) -> None:
    capsule = tmp_path / "ag_capsule.md"
    (tmp_path / "app.py").write_text("def start_server(port: int) -> None:\n    pass\n", encoding="utf-8")

    rc_build = main(
        [
            "build",
            "--workspace",
            str(tmp_path),
            "--capsule",
            str(capsule),
            "--question",
            "Should app.py bind 127.0.0.1 or 0.0.0.0?",
        ]
    )
    assert rc_build == 0
    assert "Built capsule" in capsys.readouterr().out

    rc_status = main(["status", "--json", "--capsule", str(capsule)])
    assert rc_status == 0
    status_data = json.loads(capsys.readouterr().out)
    assert status_data["capsule_exists"] is True
    assert status_data["within_budget"] is True
    assert "app.py" in status_data["targeted_files"]

    rc_copy = main(["copy", "--stdout", "--no-notify", "--capsule", str(capsule)])
    assert rc_copy == 0
    prompt = capsys.readouterr().out
    assert "def start_server(port: int) -> None:" in prompt
    assert "Should app.py bind 127.0.0.1 or 0.0.0.0?" in prompt


def test_cli_install_hooks_preserves_existing_hooks(tmp_path: Path, capsys) -> None:
    agents_dir = tmp_path / ".agents"
    agents_dir.mkdir()
    hooks_file = agents_dir / "hooks.json"
    hooks_file.write_text(
        json.dumps({"desktop-notify": {"Stop": [{"type": "command", "command": "echo hi"}]}}, indent=2),
        encoding="utf-8",
    )

    rc_install = main(["install-hooks", "--project", str(tmp_path), "--command", "ag-sidekick-hook"])
    assert rc_install == 0
    capsys.readouterr()

    merged = json.loads(hooks_file.read_text(encoding="utf-8"))
    assert "desktop-notify" in merged
    assert HOOK_ENTRY_KEY in merged
    assert merged[HOOK_ENTRY_KEY]["PreToolUse"][0]["matcher"].startswith("ask_question")
    assert isinstance(merged[HOOK_ENTRY_KEY]["Stop"], list)

    rc_uninstall = main(["install-hooks", "--project", str(tmp_path), "--uninstall"])
    assert rc_uninstall == 0
    after = json.loads(hooks_file.read_text(encoding="utf-8"))
    assert "desktop-notify" in after
    assert HOOK_ENTRY_KEY not in after


def test_cli_build_and_copy_respect_workspace_isolation(tmp_path: Path, capsys) -> None:
    ws_a = tmp_path / "proj_a"
    ws_b = tmp_path / "proj_b"
    ws_a.mkdir()
    ws_b.mkdir()
    (ws_a / "alpha.py").write_text("def run_alpha() -> None:\n    pass\n", encoding="utf-8")
    (ws_b / "beta.py").write_text("def run_beta() -> None:\n    pass\n", encoding="utf-8")

    assert main(["build", "-w", str(ws_a), "-q", "Question for alpha.py?"]) == 0
    capsys.readouterr()
    assert main(["build", "-w", str(ws_b), "-q", "Question for beta.py?"]) == 0
    capsys.readouterr()

    # Copy scoped to ws_a must still read ws_a's capsule, NOT ws_b's global latest!
    assert main(["copy", "-w", str(ws_a), "--stdout", "--no-notify"]) == 0
    out_a = capsys.readouterr().out
    assert "Question for alpha.py?" in out_a
    assert "Question for beta.py?" not in out_a


def test_cli_install_hooks_rejects_non_dict_json(tmp_path: Path, capsys) -> None:
    agents_dir = tmp_path / ".agents"
    agents_dir.mkdir()
    hooks_file = agents_dir / "hooks.json"
    hooks_file.write_text('["not", "an", "object"]\n', encoding="utf-8")

    rc = main(["install-hooks", "--project", str(tmp_path), "--command", "ag-sidekick-hook"])
    assert rc == 1
    assert "JSON object" in capsys.readouterr().err
    # Must NOT have clobbered the file
    assert hooks_file.read_text(encoding="utf-8").strip() == '["not", "an", "object"]'
