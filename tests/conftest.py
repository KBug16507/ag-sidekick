"""Hermetic test isolation so pytest never reads or mutates real user capsules/config/brain."""

from __future__ import annotations

from pathlib import Path

import pytest


@pytest.fixture(autouse=True)
def _isolate_user_state(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    runtime_dir = tmp_path / "_pytest_runtime"
    config_dir = tmp_path / "_pytest_config"
    brain_dir = tmp_path / "_pytest_brain"
    runtime_dir.mkdir(exist_ok=True)
    config_dir.mkdir(exist_ok=True)
    brain_dir.mkdir(exist_ok=True)

    monkeypatch.setenv("XDG_RUNTIME_DIR", str(runtime_dir))
    monkeypatch.setenv("XDG_CONFIG_HOME", str(config_dir))
    monkeypatch.setenv("AG_SIDEKICK_BRAIN_DIR", str(brain_dir))
    monkeypatch.delenv("AG_SIDEKICK_CAPSULE", raising=False)
    monkeypatch.delenv("AG_SIDEKICK_INTERNAL", raising=False)
