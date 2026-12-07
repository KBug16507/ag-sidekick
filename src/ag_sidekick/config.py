"""Configuration loader for ag-sidekick (environment variables + optional config.toml)."""

from __future__ import annotations

import os
import re
import shutil
import tempfile
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

from ag_sidekick.platform.paths import get_capsule_path, get_config_file_path

DEFAULT_AGY_MODEL = "gemini-4-hydrogen-low"
DEFAULT_AGY_DEEP_MODEL = "gemini-4-carbon-low"
DEFAULT_GEMINI_MODEL = "gemini-2.5-flash-lite"
DEFAULT_OPENAI_MODEL = "gpt-4o-mini"
DEFAULT_GEMINI_BASE_URL = "https://generativelanguage.googleapis.com/v1beta"
DEFAULT_OPENAI_BASE_URL = "https://api.openai.com/v1"
HARD_MAX_WORDS = 2450


@dataclass(slots=True)
class SidekickConfig:
    """Runtime configuration for Phase 1 & Phase 2."""

    capsule_path: Path = field(default_factory=get_capsule_path)
    capsule_explicit: bool = True
    max_words: int = 2400
    lang: str = "vi"
    provider: str = "auto"
    model: str = ""
    agy_model: str = DEFAULT_AGY_MODEL
    agy_deep_model: str = DEFAULT_AGY_DEEP_MODEL
    base_url: str = ""
    api_key: str = ""
    terminal_cmd: str = ""
    timeout_seconds: float = 45.0

    def clamped_max_words(self) -> int:
        return max(400, min(int(self.max_words), HARD_MAX_WORDS))


def _load_toml_config() -> dict[str, object]:
    cfg_path = get_config_file_path()
    if not cfg_path.is_file():
        return {}
    try:
        with cfg_path.open("rb") as f:
            data = tomllib.load(f)
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def _pick_str(env_key: str, toml_data: dict[str, object], toml_key: str, default: str = "") -> str:
    val = os.environ.get(env_key)
    if val is not None and val.strip():
        return val.strip()
    raw = toml_data.get(toml_key)
    if isinstance(raw, str) and raw.strip():
        return raw.strip()
    return default


def load_config(
    *,
    capsule_override: str | Path | None = None,
    workspace: str | Path | None = None,
    lang_override: str | None = None,
    provider_override: str | None = None,
    model_override: str | None = None,
    deep_model_override: str | None = None,
    base_url_override: str | None = None,
    max_words_override: int | None = None,
) -> SidekickConfig:
    """Load configuration from env vars, optional config.toml, and CLI overrides."""
    toml_data = _load_toml_config()

    raw_toml_cap = toml_data.get("capsule_path")
    toml_capsule = raw_toml_cap.strip() if isinstance(raw_toml_cap, str) and raw_toml_cap.strip() else None
    env_capsule = os.environ.get("AG_SIDEKICK_CAPSULE", "").strip() or None
    explicit_capsule = capsule_override or env_capsule or toml_capsule
    capsule_explicit = bool(explicit_capsule)
    capsule_path = get_capsule_path(explicit_capsule, workspace=workspace)

    max_words = 2400
    env_max = os.environ.get("AG_SIDEKICK_MAX_WORDS", "").strip()
    raw_max = env_max if env_max else toml_data.get("max_words")
    if raw_max is not None:
        try:
            max_words = int(str(raw_max).strip())
        except ValueError:
            pass
    if max_words_override is not None:
        max_words = max_words_override
    max_words = max(400, min(max_words, HARD_MAX_WORDS))

    lang = (lang_override or _pick_str("AG_SIDEKICK_LANG", toml_data, "lang", "vi")).lower()
    if lang not in ("vi", "en"):
        lang = "vi"

    provider = (provider_override or _pick_str("AG_SIDEKICK_PROVIDER", toml_data, "provider", "auto")).lower()
    if provider not in ("auto", "agy", "gemini", "openai"):
        provider = "auto"

    model = model_override or _pick_str("AG_SIDEKICK_MODEL", toml_data, "model", "")
    agy_model = _pick_str("AG_SIDEKICK_AGY_MODEL", toml_data, "agy_model", DEFAULT_AGY_MODEL)
    agy_deep_model = (
        deep_model_override
        or _pick_str("AG_SIDEKICK_DEEP_MODEL", toml_data, "agy_deep_model", DEFAULT_AGY_DEEP_MODEL)
    )
    base_url = base_url_override or _pick_str("AG_SIDEKICK_BASE_URL", toml_data, "base_url", "")
    terminal_cmd = _pick_str("AG_SIDEKICK_TERMINAL", toml_data, "terminal_cmd", "")

    api_key = ""
    for key_env in ("AG_SIDEKICK_API_KEY", "GEMINI_API_KEY", "GOOGLE_API_KEY", "OPENAI_API_KEY"):
        candidate = os.environ.get(key_env, "").strip()
        if candidate:
            api_key = candidate
            break
    if not api_key and isinstance(toml_data.get("api_key"), str):
        api_key = str(toml_data["api_key"]).strip()

    timeout_seconds = 45.0
    env_timeout = os.environ.get("AG_SIDEKICK_TIMEOUT", "").strip()
    raw_timeout = env_timeout if env_timeout else toml_data.get("timeout_seconds")
    if raw_timeout is not None:
        try:
            timeout_seconds = max(5.0, float(str(raw_timeout).strip()))
        except ValueError:
            pass

    return SidekickConfig(
        capsule_path=capsule_path,
        capsule_explicit=capsule_explicit,
        max_words=max_words,
        lang=lang,
        provider=provider,
        model=model,
        agy_model=agy_model,
        agy_deep_model=agy_deep_model,
        base_url=base_url,
        api_key=api_key,
        terminal_cmd=terminal_cmd,
        timeout_seconds=timeout_seconds,
    )


def resolve_provider_and_model(cfg: SidekickConfig) -> tuple[str, str, str]:
    """Resolve effective (provider, model, base_url) from SidekickConfig."""
    provider = cfg.provider
    base_url = cfg.base_url.strip()

    if provider == "auto":
        if base_url and "generativelanguage.googleapis.com" not in base_url.lower():
            provider = "openai"
        elif cfg.api_key:
            if (
                not os.environ.get("AG_SIDEKICK_API_KEY", "").strip()
                and not os.environ.get("GEMINI_API_KEY", "").strip()
                and not os.environ.get("GOOGLE_API_KEY", "").strip()
                and os.environ.get("OPENAI_API_KEY", "").strip()
            ):
                provider = "openai"
            else:
                provider = "gemini"
        elif shutil.which("agy"):
            provider = "agy"
        else:
            provider = "gemini"

    if provider == "agy":
        model = cfg.model or cfg.agy_model or DEFAULT_AGY_MODEL
        return "agy", model, "local:agy"
    if provider == "openai":
        model = cfg.model or DEFAULT_OPENAI_MODEL
        resolved_base = base_url or DEFAULT_OPENAI_BASE_URL
        return "openai", model, resolved_base.rstrip("/")

    model = cfg.model or DEFAULT_GEMINI_MODEL
    resolved_base = base_url or DEFAULT_GEMINI_BASE_URL
    return "gemini", model, resolved_base.rstrip("/")


def save_default_model(
    model: str,
    *,
    deep: bool = False,
    provider: str = "agy",
    config_path: Path | None = None,
) -> Path:
    """Persist the chosen default model to ~/.config/ag-sidekick/config.toml."""
    target = config_path if config_path is not None else get_config_file_path()
    key = "agy_deep_model" if (provider == "agy" and deep) else ("agy_model" if provider == "agy" else "model")
    clean_model = model.replace("\r", "").replace("\n", "").strip()
    escaped_val = clean_model.replace("\\", "\\\\").replace('"', '\\"')
    new_line = f'{key} = "{escaped_val}"'

    lines: list[str] = []
    if target.is_file():
        lines = target.read_text(encoding="utf-8", errors="replace").splitlines()

    key_re = re.compile(rf"^\s*{re.escape(key)}\s*=")
    table_re = re.compile(r"^\s*\[")
    first_table_idx = next((idx for idx, ln in enumerate(lines) if table_re.match(ln)), len(lines))

    replaced = False
    for idx in range(first_table_idx):
        if key_re.match(lines[idx]):
            lines[idx] = new_line
            replaced = True
            break
    if not replaced:
        lines.insert(first_table_idx, new_line)

    content = "\n".join(lines).rstrip() + "\n"
    target.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{target.name}.", suffix=".tmp", dir=str(target.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(content)
        os.replace(tmp_path, target)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise
    return target
