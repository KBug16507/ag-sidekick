//! Phase 2 — Mode A: Zero-Quota Clipboard Handoff (`ag-sidekick copy`).

use crate::capsule::builder::{build_capsule, count_words, CapsuleInput};
use crate::capsule::transcript::discover_latest_transcript;
use crate::config::SidekickConfig;
use crate::i18n;
use crate::platform::clipboard::copy_to_clipboard;
use crate::platform::notify::send_notification;
use crate::platform::paths::get_meta_path;
use crate::prompts::build_clipboard_prompt;
use crate::redact::redact_text;
use serde_json::Value;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Resolve `(workspace_path, is_known_workspace)` from explicit arg or capsule metadata.
pub fn resolve_effective_workspace(
    capsule_path: &Path,
    workspace: Option<&Path>,
) -> (PathBuf, bool) {
    if let Some(ws) = workspace {
        let resolved = std::fs::canonicalize(ws).unwrap_or_else(|_| ws.to_path_buf());
        return (resolved, true);
    }

    let meta_path = get_meta_path(capsule_path);
    if meta_path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(&meta_path) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(raw_ws) = val.get("workspace").and_then(|v| v.as_str()) {
                    let trimmed = raw_ws.trim();
                    if !trimmed.is_empty() {
                        let candidate = PathBuf::from(trimmed);
                        if candidate.is_dir() {
                            let resolved =
                                std::fs::canonicalize(&candidate).unwrap_or(candidate);
                            return (resolved, true);
                        }
                    }
                }
            }
        }
    }

    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let resolved = std::fs::canonicalize(&cwd).unwrap_or(cwd);
    (resolved, false)
}

/// Load `ag_capsule.md`, or lazily build it locally (0 tokens) if missing or `refresh == true`.
pub fn load_or_build_capsule(
    cfg: &mut SidekickConfig,
    refresh: bool,
    workspace: Option<&Path>,
) -> io::Result<(String, usize)> {
    let capsule_path = cfg.capsule_path.clone();
    if refresh || !capsule_path.is_file() {
        let (ws, is_known_ws) = resolve_effective_workspace(&capsule_path, workspace);
        let mut transcript = discover_latest_transcript(Some(&ws), 25, false);
        if transcript.is_none() && !is_known_ws {
            transcript = discover_latest_transcript(None, 25, false);
        }
        let mut inp = CapsuleInput::new(
            ws,
            if refresh {
                "on_demand_refresh"
            } else {
                "on_demand_init"
            },
        );
        inp.transcript_path = transcript;
        let explicit_arg = if cfg.capsule_explicit {
            Some(capsule_path.as_path())
        } else {
            None
        };
        let res = build_capsule(inp, explicit_arg, cfg.clamped_max_words())?;
        if !cfg.capsule_explicit && workspace.is_some() {
            cfg.capsule_path = res.capsule_path;
        }
        return Ok((res.content, res.redaction_count));
    }

    let raw = std::fs::read_to_string(&capsule_path)?;
    Ok((raw, 0))
}

/// Wrap `ag_capsule.md` with the interpreter prompt, redact (defense-in-depth), copy, and notify.
pub fn run_copy_mode(
    cfg: &mut SidekickConfig,
    refresh: bool,
    to_stdout: bool,
    notify: bool,
    workspace: Option<&Path>,
) -> i32 {
    let (capsule_md, build_redactions) = match load_or_build_capsule(cfg, refresh, workspace) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] failed to load/build capsule: {e}");
            return 1;
        }
    };

    let prompt = build_clipboard_prompt(&capsule_md, cfg.lang);
    let (safe_prompt, extra_redactions) = redact_text(&prompt);
    let total_redactions = build_redactions + extra_redactions;
    let words = count_words(&safe_prompt);

    if to_stdout {
        let mut out = io::stdout().lock();
        let _ = out.write_all(safe_prompt.as_bytes());
        if !safe_prompt.ends_with('\n') {
            let _ = out.write_all(b"\n");
        }
        let _ = out.flush();
        return 0;
    }

    match copy_to_clipboard(&safe_prompt) {
        Ok(backend) => {
            if notify {
                let ui = i18n::strings(cfg.lang);
                let body = format!("~{words} {}", ui.copy_notif_body_fmt);
                send_notification(ui.copy_notif_title, &body, "ag-sidekick", "normal");
            }
            let redact_note = if total_redactions > 0 {
                format!(", redacted={total_redactions}")
            } else {
                String::new()
            };
            let _ = writeln!(
                io::stderr(),
                "[ag-sidekick] copied ~{words} words via {backend}{redact_note} (capsule: {})",
                cfg.capsule_path.display()
            );
            0
        }
        Err(detail) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] clipboard copy failed: {detail}");
            let _ = writeln!(
                io::stderr(),
                "Tip: run `ag-sidekick copy --stdout` or install a system clipboard utility."
            );
            1
        }
    }
}
