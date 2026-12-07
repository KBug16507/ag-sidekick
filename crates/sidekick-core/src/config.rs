//! Configuration loader for `ag-sidekick` (CLI overrides > env vars > `config.toml` > defaults).

use crate::i18n::Lang;
use crate::platform::paths::{get_capsule_path, get_config_file_path};
use regex::Regex;
use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub const DEFAULT_AGY_MODEL: &str = "gemini-4-hydrogen-low";
pub const DEFAULT_AGY_DEEP_MODEL: &str = "gemini-4-carbon-low";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash-lite";
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const HARD_MAX_WORDS: usize = 2450;

#[derive(Debug, Clone)]
pub struct SidekickConfig {
    pub capsule_path: PathBuf,
    pub capsule_explicit: bool,
    pub max_words: usize,
    pub lang: Lang,
    pub provider: String,
    pub model: String,
    pub agy_model: String,
    pub agy_deep_model: String,
    pub base_url: String,
    pub api_key: String,
    pub terminal_cmd: String,
    pub timeout_seconds: f64,
}

impl Default for SidekickConfig {
    fn default() -> Self {
        Self {
            capsule_path: get_capsule_path(None, None),
            capsule_explicit: true,
            max_words: 2400,
            lang: Lang::En,
            provider: "auto".to_string(),
            model: String::new(),
            agy_model: DEFAULT_AGY_MODEL.to_string(),
            agy_deep_model: DEFAULT_AGY_DEEP_MODEL.to_string(),
            base_url: String::new(),
            api_key: String::new(),
            terminal_cmd: String::new(),
            timeout_seconds: 45.0,
        }
    }
}

impl SidekickConfig {
    pub fn clamped_max_words(&self) -> usize {
        self.max_words.clamp(400, HARD_MAX_WORDS)
    }
}

#[derive(Debug, Default)]
pub struct LoadConfigOptions<'a> {
    pub capsule_override: Option<&'a Path>,
    pub workspace: Option<&'a Path>,
    pub lang_override: Option<&'a str>,
    pub provider_override: Option<&'a str>,
    pub model_override: Option<&'a str>,
    pub deep_model_override: Option<&'a str>,
    pub base_url_override: Option<&'a str>,
    pub max_words_override: Option<usize>,
}

fn load_toml_table(path: &Path) -> toml::Table {
    if !path.is_file() {
        return toml::Table::new();
    }
    match std::fs::read_to_string(path) {
        Ok(raw) => raw.parse::<toml::Table>().unwrap_or_default(),
        Err(_) => toml::Table::new(),
    }
}

fn pick_str(env_key: &str, toml_data: &toml::Table, toml_key: &str, default: &str) -> String {
    if let Ok(val) = env::var(env_key) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Some(raw) = toml_data.get(toml_key).and_then(|v| v.as_str()) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    default.to_string()
}

/// Load configuration with strict precedence: CLI overrides > env vars > `config.toml` > defaults.
pub fn load_config(opts: LoadConfigOptions<'_>) -> SidekickConfig {
    let toml_data = load_toml_table(&get_config_file_path());

    let env_capsule = env::var("AG_SIDEKICK_CAPSULE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let toml_capsule = toml_data
        .get("capsule_path")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let explicit_pb: Option<PathBuf> = opts
        .capsule_override
        .map(Path::to_path_buf)
        .or_else(|| env_capsule.map(PathBuf::from))
        .or_else(|| toml_capsule.map(PathBuf::from));
    let capsule_explicit = explicit_pb.is_some();
    let capsule_path = get_capsule_path(explicit_pb.as_deref(), opts.workspace);

    let mut max_words: usize = 2400;
    let env_max = env::var("AG_SIDEKICK_MAX_WORDS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(s) = env_max {
        if let Ok(parsed) = s.parse::<usize>() {
            max_words = parsed;
        }
    } else if let Some(val) = toml_data.get("max_words") {
        if let Some(i) = val.as_integer() {
            if i > 0 {
                max_words = i as usize;
            }
        } else if let Some(s) = val.as_str() {
            if let Ok(parsed) = s.trim().parse::<usize>() {
                max_words = parsed;
            }
        }
    }
    if let Some(ov) = opts.max_words_override {
        max_words = ov;
    }
    max_words = max_words.clamp(400, HARD_MAX_WORDS);

    let raw_lang = opts
        .lang_override
        .map(str::to_string)
        .unwrap_or_else(|| pick_str("AG_SIDEKICK_LANG", &toml_data, "lang", "en"));
    let lang = Lang::parse(&raw_lang);

    let mut provider = opts
        .provider_override
        .map(str::to_string)
        .unwrap_or_else(|| pick_str("AG_SIDEKICK_PROVIDER", &toml_data, "provider", "auto"))
        .to_ascii_lowercase();
    if !matches!(provider.as_str(), "auto" | "agy" | "gemini" | "openai") {
        provider = "auto".to_string();
    }

    let model = opts
        .model_override
        .map(str::to_string)
        .unwrap_or_else(|| pick_str("AG_SIDEKICK_MODEL", &toml_data, "model", ""));
    let agy_model = pick_str(
        "AG_SIDEKICK_AGY_MODEL",
        &toml_data,
        "agy_model",
        DEFAULT_AGY_MODEL,
    );
    let agy_deep_model = opts
        .deep_model_override
        .map(str::to_string)
        .unwrap_or_else(|| {
            pick_str(
                "AG_SIDEKICK_DEEP_MODEL",
                &toml_data,
                "agy_deep_model",
                DEFAULT_AGY_DEEP_MODEL,
            )
        });
    let base_url = opts
        .base_url_override
        .map(str::to_string)
        .unwrap_or_else(|| pick_str("AG_SIDEKICK_BASE_URL", &toml_data, "base_url", ""));
    let terminal_cmd = pick_str("AG_SIDEKICK_TERMINAL", &toml_data, "terminal_cmd", "");

    let mut api_key = String::new();
    for key_env in [
        "AG_SIDEKICK_API_KEY",
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "OPENAI_API_KEY",
    ] {
        if let Ok(val) = env::var(key_env) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                api_key = trimmed.to_string();
                break;
            }
        }
    }
    if api_key.is_empty() {
        if let Some(s) = toml_data.get("api_key").and_then(|v| v.as_str()) {
            api_key = s.trim().to_string();
        }
    }

    let mut timeout_seconds: f64 = 45.0;
    let env_timeout = env::var("AG_SIDEKICK_TIMEOUT")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let Some(s) = env_timeout {
        if let Ok(v) = s.parse::<f64>() {
            timeout_seconds = v.max(5.0);
        }
    } else if let Some(val) = toml_data.get("timeout_seconds") {
        if let Some(f) = val.as_float() {
            timeout_seconds = f.max(5.0);
        } else if let Some(i) = val.as_integer() {
            timeout_seconds = (i as f64).max(5.0);
        }
    }

    SidekickConfig {
        capsule_path,
        capsule_explicit,
        max_words,
        lang,
        provider,
        model,
        agy_model,
        agy_deep_model,
        base_url,
        api_key,
        terminal_cmd,
        timeout_seconds,
    }
}

fn env_non_empty(key: &str) -> bool {
    env::var(key)
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
}

/// Resolve effective `(provider, model, base_url)` from `SidekickConfig`.
pub fn resolve_provider_and_model(cfg: &SidekickConfig) -> (String, String, String) {
    let mut provider = cfg.provider.clone();
    let base_url = cfg.base_url.trim().to_string();

    if provider == "auto" {
        if !base_url.is_empty()
            && !base_url
                .to_ascii_lowercase()
                .contains("generativelanguage.googleapis.com")
        {
            provider = "openai".to_string();
        } else if !cfg.api_key.is_empty() {
            if !env_non_empty("AG_SIDEKICK_API_KEY")
                && !env_non_empty("GEMINI_API_KEY")
                && !env_non_empty("GOOGLE_API_KEY")
                && env_non_empty("OPENAI_API_KEY")
            {
                provider = "openai".to_string();
            } else {
                provider = "gemini".to_string();
            }
        } else if which::which("agy").is_ok() {
            provider = "agy".to_string();
        } else {
            provider = "gemini".to_string();
        }
    }

    if provider == "agy" {
        let model = if !cfg.model.is_empty() {
            cfg.model.clone()
        } else if !cfg.agy_model.is_empty() {
            cfg.agy_model.clone()
        } else {
            DEFAULT_AGY_MODEL.to_string()
        };
        return ("agy".to_string(), model, "local:agy".to_string());
    }

    if provider == "openai" {
        let model = if !cfg.model.is_empty() {
            cfg.model.clone()
        } else {
            DEFAULT_OPENAI_MODEL.to_string()
        };
        let resolved_base = if !base_url.is_empty() {
            base_url
        } else {
            DEFAULT_OPENAI_BASE_URL.to_string()
        };
        return (
            "openai".to_string(),
            model,
            resolved_base.trim_end_matches('/').to_string(),
        );
    }

    let model = if !cfg.model.is_empty() {
        cfg.model.clone()
    } else {
        DEFAULT_GEMINI_MODEL.to_string()
    };
    let resolved_base = if !base_url.is_empty() {
        base_url
    } else {
        DEFAULT_GEMINI_BASE_URL.to_string()
    };
    (
        "gemini".to_string(),
        model,
        resolved_base.trim_end_matches('/').to_string(),
    )
}

/// Persist the chosen default model to `config.toml` at top-level (before any `[table]` header).
pub fn save_default_model(
    model: &str,
    deep: bool,
    provider: &str,
    config_path: Option<&Path>,
) -> std::io::Result<PathBuf> {
    let target = config_path
        .map(Path::to_path_buf)
        .unwrap_or_else(get_config_file_path);
    let key = if provider == "agy" && deep {
        "agy_deep_model"
    } else if provider == "agy" {
        "agy_model"
    } else {
        "model"
    };

    let clean_model = model.replace(['\r', '\n'], "").trim().to_string();
    let escaped_val = clean_model.replace('\\', "\\\\").replace('"', "\\\"");
    let new_line = format!("{key} = \"{escaped_val}\"");

    let mut lines: Vec<String> = if target.is_file() {
        std::fs::read_to_string(&target)?
            .lines()
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };

    let key_re = Regex::new(&format!(r"^\s*{}\s*=", regex::escape(key))).expect("valid regex");
    let table_re = Regex::new(r"^\s*\[").expect("valid regex");

    let first_table_idx = lines
        .iter()
        .position(|ln| table_re.is_match(ln))
        .unwrap_or(lines.len());

    let mut replaced = false;
    for ln in lines.iter_mut().take(first_table_idx) {
        if key_re.is_match(ln) {
            *ln = new_line.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        lines.insert(first_table_idx, new_line);
    }

    let content = format!("{}\n", lines.join("\n").trim_end());
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let parent_dir = target.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = NamedTempFile::new_in(parent_dir)?;
    tmp.write_all(content.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&target).map_err(|e| e.error)?;

    Ok(target)
}
