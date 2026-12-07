//! Cross-platform path helpers for runtime capsules, config, and Antigravity directories.

use sha1::{Digest, Sha1};
use std::env;
use std::path::{Path, PathBuf};

pub const ANTIGRAVITY_SURFACES: &[&str] = &["antigravity-cli", "antigravity", "antigravity-ide"];

/// Expand a leading `~` or `~/` to the current user's home directory.
pub fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        if let Some(home) = dirs::home_dir() {
            return home;
        }
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

/// Return the user's runtime directory (`$XDG_RUNTIME_DIR` -> `/run/user/<uid>` on Unix -> OS temp dir).
pub fn get_runtime_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_RUNTIME_DIR") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() {
                return p;
            }
        }
    }

    #[cfg(unix)]
    {
        let uid = unsafe { libc::geteuid() };
        let uid_dir = PathBuf::from(std::path::MAIN_SEPARATOR.to_string())
            .join("run")
            .join("user")
            .join(uid.to_string());
        if uid_dir.is_dir() {
            return uid_dir;
        }
    }

    env::temp_dir()
}

/// Return a deterministic workspace-scoped capsule path (`ag_capsule_<sha1[:10]>.md`).
pub fn get_workspace_capsule_path(workspace: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let resolved_str = resolved.to_string_lossy();
    let mut hasher = Sha1::new();
    hasher.update(resolved_str.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    get_runtime_dir().join(format!("ag_capsule_{}.md", &hex[..10]))
}

/// Resolve the active context capsule markdown path.
///
/// Priority: explicit override -> `AG_SIDEKICK_CAPSULE` -> workspace-scoped capsule
/// (when workspace is provided) -> global latest `ag_capsule.md`.
pub fn get_capsule_path(override_path: Option<&Path>, workspace: Option<&Path>) -> PathBuf {
    if let Some(ov) = override_path {
        let s = ov.to_string_lossy();
        if !s.trim().is_empty() {
            return expand_tilde(&s);
        }
    }
    if let Ok(env_ov) = env::var("AG_SIDEKICK_CAPSULE") {
        let trimmed = env_ov.trim();
        if !trimmed.is_empty() {
            return expand_tilde(trimmed);
        }
    }
    if let Some(ws) = workspace {
        return get_workspace_capsule_path(ws);
    }
    get_runtime_dir().join("ag_capsule.md")
}

/// Return the companion JSON metadata path next to the capsule file (`<stem>.meta.json`).
pub fn get_meta_path(capsule_path: &Path) -> PathBuf {
    let stem = capsule_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("ag_capsule");
    capsule_path.with_file_name(format!("{stem}.meta.json"))
}

/// Return the optional user `config.toml` path.
pub fn get_config_file_path() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            let trimmed = appdata.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join("ag-sidekick")
                    .join("config.toml");
            }
        }
    }

    if let Ok(xdg_cfg) = env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg_cfg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed)
                .join("ag-sidekick")
                .join("config.toml");
        }
    }

    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("ag-sidekick")
        .join("config.toml")
}

/// Return existing Antigravity brain directories across CLI, Desktop, and IDE.
pub fn get_antigravity_brain_dirs() -> Vec<PathBuf> {
    let mut dirs_out = Vec::new();
    if let Ok(ov) = env::var("AG_SIDEKICK_BRAIN_DIR") {
        let trimmed = ov.trim();
        if !trimmed.is_empty() {
            for p in env::split_paths(trimmed) {
                let expanded = expand_tilde(&p.to_string_lossy());
                if expanded.is_dir() && !dirs_out.contains(&expanded) {
                    dirs_out.push(expanded);
                }
            }
            if !dirs_out.is_empty() {
                return dirs_out;
            }
        }
    }

    if let Some(home) = dirs::home_dir() {
        let gemini_root = home.join(".gemini");
        for surface in ANTIGRAVITY_SURFACES {
            let candidate = gemini_root.join(surface).join("brain");
            if candidate.is_dir() && !dirs_out.contains(&candidate) {
                dirs_out.push(candidate);
            }
        }
    }
    dirs_out
}

/// Return Antigravity's global `hooks.json` path (`~/.gemini/config/hooks.json`).
pub fn get_global_hooks_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".gemini")
        .join("config")
        .join("hooks.json")
}

/// Normalize a relative path to forward slashes without leading `./`.
pub fn normalize_rel_path(path_str: &str) -> String {
    let mut norm = path_str.replace('\\', "/").trim().to_string();
    while let Some(stripped) = norm.strip_prefix("./") {
        norm = stripped.to_string();
    }
    norm
}
