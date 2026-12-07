"""Cross-platform path helpers for runtime files and Antigravity directories."""

from __future__ import annotations

import hashlib
import os
import sys
import tempfile
from pathlib import Path

ANTIGRAVITY_SURFACES = ("antigravity-cli", "antigravity", "antigravity-ide")


def get_runtime_dir() -> Path:
    """Return the user's runtime directory ($XDG_RUNTIME_DIR -> /run/user/<uid> -> tempdir)."""
    xdg = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    if xdg:
        xdg_path = Path(xdg)
        if xdg_path.is_dir():
            return xdg_path

    if sys.platform != "win32" and hasattr(os, "getuid"):
        uid_dir = Path(os.sep, "run", "user", str(os.getuid()))
        if uid_dir.is_dir():
            return uid_dir

    return Path(tempfile.gettempdir())


def get_workspace_capsule_path(workspace: str | Path) -> Path:
    """Return a deterministic workspace-scoped capsule path for multi-tab isolation."""
    ws_path = Path(workspace)
    try:
        resolved = str(ws_path.resolve())
    except OSError:
        resolved = str(ws_path)
    ws_hash = hashlib.sha1(resolved.encode("utf-8")).hexdigest()[:10]
    return get_runtime_dir() / f"ag_capsule_{ws_hash}.md"


def get_capsule_path(
    override: str | Path | None = None,
    *,
    workspace: str | Path | None = None,
) -> Path:
    """Resolve the active context capsule markdown path.

    Priority: explicit override -> AG_SIDEKICK_CAPSULE -> workspace-scoped capsule
    (when workspace is provided) -> global latest ag_capsule.md.
    """
    if override:
        return Path(override).expanduser()
    env_override = os.environ.get("AG_SIDEKICK_CAPSULE", "").strip()
    if env_override:
        return Path(env_override).expanduser()
    if workspace is not None:
        return get_workspace_capsule_path(workspace)
    return get_runtime_dir() / "ag_capsule.md"


def get_meta_path(capsule_path: Path | None = None) -> Path:
    """Return the companion JSON metadata path next to the capsule file."""
    target = capsule_path if capsule_path is not None else get_capsule_path()
    return target.with_name(f"{target.stem}.meta.json")


def get_config_file_path() -> Path:
    """Return the optional user config.toml path."""
    if sys.platform == "win32":
        appdata = os.environ.get("APPDATA", "").strip()
        if appdata:
            return Path(appdata) / "ag-sidekick" / "config.toml"
    xdg_cfg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    if xdg_cfg:
        return Path(xdg_cfg) / "ag-sidekick" / "config.toml"
    return Path.home() / ".config" / "ag-sidekick" / "config.toml"


def get_antigravity_brain_dirs() -> list[Path]:
    """Return existing Antigravity brain directories across CLI, Desktop, and IDE."""
    dirs: list[Path] = []
    override = os.environ.get("AG_SIDEKICK_BRAIN_DIR", "").strip()
    if override:
        for raw in override.split(os.pathsep):
            p = Path(raw).expanduser()
            if p.is_dir() and p not in dirs:
                dirs.append(p)
        if dirs:
            return dirs

    gemini_root = Path.home() / ".gemini"
    for surface in ANTIGRAVITY_SURFACES:
        candidate = gemini_root / surface / "brain"
        if candidate.is_dir() and candidate not in dirs:
            dirs.append(candidate)
    return dirs


def get_global_hooks_path() -> Path:
    """Return Antigravity's global hooks.json path."""
    return Path.home() / ".gemini" / "config" / "hooks.json"


def normalize_rel_path(path_str: str) -> str:
    """Normalize a relative path to forward slashes without a leading './'."""
    norm = path_str.replace("\\", "/").strip()
    while norm.startswith("./"):
        norm = norm[2:]
    return norm
