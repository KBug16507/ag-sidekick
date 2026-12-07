//! Fast Pure-Rust CLI dispatcher for `ag-sidekick`.

mod tui;

use chrono::{DateTime, Utc};
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use sidekick_core::capsule::builder::{atomic_write_text, build_capsule, count_words, CapsuleInput};
use sidekick_core::capsule::transcript::discover_latest_transcript;
use sidekick_core::capture::hook_handler::run_hook_stdio;
use sidekick_core::capture::log_watcher::watch_loop;
use sidekick_core::capture::pty_wrapper::run_pty_wrap;
use sidekick_core::config::{load_config, resolve_provider_and_model, LoadConfigOptions};
use sidekick_core::explain::clipboard_mode::run_copy_mode;
use sidekick_core::explain::llm::has_llm_credentials;
use sidekick_core::platform::clipboard::detect_clipboard_backend;
use sidekick_core::platform::notify::detect_notify_backend;
use sidekick_core::platform::paths::{expand_tilde, get_global_hooks_path, get_meta_path};
use sidekick_core::platform::popup::{detect_popup_backend, launch_popup};
use sidekick_core::VERSION;
use std::env;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const HOOK_ENTRY_KEY: &str = "ag-sidekick-capsule";

#[derive(Parser)]
#[command(
    name = "ag-sidekick",
    version = VERSION,
    about = "Zero-idle-token local context capsule & read-only side-channel explainer for Antigravity."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Antigravity PreToolUse/Stop lifecycle hook handler (stdin->stdout JSON).
    Hook,

    /// Manually build/refresh ag_capsule.md locally (0 tokens).
    Build {
        /// Workspace directory (default: current directory).
        #[arg(short = 'w', long, default_value = ".")]
        workspace: PathBuf,
        /// Explicit Antigravity transcript.jsonl path.
        #[arg(short = 't', long)]
        transcript: Option<String>,
        /// Explicit active question text.
        #[arg(short = 'q', long, default_value = "")]
        question: String,
        /// Extra targeted file(s) to extract signatures from.
        #[arg(short = 'f', long = "file")]
        files: Vec<String>,
        /// Override capsule output path.
        #[arg(long)]
        capsule: Option<PathBuf>,
        /// Word ceiling (<2500).
        #[arg(long)]
        max_words: Option<usize>,
    },

    /// Lightweight incremental transcript.jsonl watcher (CLI & Desktop).
    Watch {
        /// Workspace directory (default: current directory).
        #[arg(short = 'w', long, default_value = ".")]
        workspace: PathBuf,
        /// Explicit transcript.jsonl to tail.
        #[arg(short = 't', long)]
        transcript: Option<String>,
        /// Poll interval in seconds (default: 0.5).
        #[arg(long, default_value_t = 0.5)]
        interval: f64,
        /// Build once from latest transcript and exit.
        #[arg(long)]
        once: bool,
        /// Override capsule output path.
        #[arg(long)]
        capsule: Option<PathBuf>,
    },

    /// Cross-platform transparent PTY wrapper around Antigravity CLI (`agy`).
    Wrap {
        /// Workspace directory.
        #[arg(short = 'w', long, default_value = ".")]
        workspace: PathBuf,
        /// Override capsule output path.
        #[arg(long)]
        capsule: Option<PathBuf>,
        /// Command to wrap (default: agy).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },

    /// Mode A: Zero-quota clipboard handoff for Gemini Web.
    Copy {
        /// Explanation language (`en` or `vi`; default: `en`).
        #[arg(long, value_parser = ["en", "vi"])]
        lang: Option<String>,
        /// Rebuild capsule locally before copying.
        #[arg(long)]
        refresh: bool,
        /// Print prompt to stdout instead of clipboard.
        #[arg(long)]
        stdout: bool,
        /// Suppress desktop notification.
        #[arg(long)]
        no_notify: bool,
        /// Workspace directory for multi-tab capsule isolation.
        #[arg(short = 'w', long)]
        workspace: Option<PathBuf>,
        /// Override capsule file path.
        #[arg(long)]
        capsule: Option<PathBuf>,
    },

    /// Mode B: Instant read-only ephemeral TUI split/popup explainer.
    Ask {
        /// Optional custom initial question.
        #[arg(value_name = "QUESTION")]
        question: Vec<String>,
        /// Force launch in tmux popup or floating terminal window.
        #[arg(long)]
        popup: bool,
        /// Force run inline in the current terminal/split.
        #[arg(long)]
        inline: bool,
        /// Override fast LLM model (default: gemini-4-hydrogen-low for agy).
        #[arg(long)]
        model: Option<String>,
        /// Override /deep Read-Only model (default: gemini-4-carbon-low).
        #[arg(long)]
        deep_model: Option<String>,
        /// LLM backend (`auto`, `agy`, `gemini`, `openai`).
        #[arg(long, value_parser = ["auto", "agy", "gemini", "openai"])]
        provider: Option<String>,
        /// Custom API base URL (e.g. http://localhost:11434/v1 for Ollama).
        #[arg(long)]
        base_url: Option<String>,
        /// Explanation language (`en` or `vi`; default: `en`).
        #[arg(long, value_parser = ["en", "vi"])]
        lang: Option<String>,
        /// Rebuild capsule locally before opening.
        #[arg(long)]
        refresh: bool,
        /// Auto-explain Active Question & A/B/C immediately on open.
        #[arg(long)]
        auto: bool,
        /// Wait for user input first (default).
        #[arg(long)]
        no_auto: bool,
        /// Workspace directory for multi-tab capsule isolation.
        #[arg(short = 'w', long)]
        workspace: Option<PathBuf>,
        /// Override capsule file path.
        #[arg(long)]
        capsule: Option<PathBuf>,
    },

    /// Inspect current capsule status, backends, and hooks.
    Status {
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
        /// Inspect workspace-scoped capsule.
        #[arg(short = 'w', long)]
        workspace: Option<PathBuf>,
        /// Override capsule file path.
        #[arg(long)]
        capsule: Option<PathBuf>,
    },

    /// Safely merge ag-sidekick into Antigravity hooks.json.
    InstallHooks {
        /// Install in ~/.gemini/config/hooks.json.
        #[arg(long = "global")]
        global_hooks: bool,
        /// Project root for .agents/hooks.json (default: .).
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Custom hook command override.
        #[arg(long)]
        command: Option<String>,
        /// Remove ag-sidekick hook entry.
        #[arg(long)]
        uninstall: bool,
    },
}

fn resolve_dir(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn format_age(iso_ts: &str) -> String {
    if iso_ts.is_empty() {
        return "unknown".to_string();
    }
    let Ok(dt) = DateTime::parse_from_rfc3339(iso_ts) else {
        return iso_ts.to_string();
    };
    let delta = (Utc::now() - dt.with_timezone(&Utc)).num_seconds().max(0);
    if delta < 60 {
        format!("{delta}s ago")
    } else if delta < 3600 {
        format!("{}m {}s ago", delta / 60, delta % 60)
    } else {
        format!("{}h {}m ago", delta / 3600, (delta % 3600) / 60)
    }
}

fn hook_installed_in(hooks_path: &Path) -> bool {
    if !hooks_path.is_file() {
        return false;
    }
    let Ok(raw) = std::fs::read_to_string(hooks_path) else {
        return false;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_object().map(|m| m.contains_key(HOOK_ENTRY_KEY)))
        .unwrap_or(false)
}

fn cmd_build(
    workspace: PathBuf,
    transcript: Option<String>,
    question: String,
    files: Vec<String>,
    capsule: Option<PathBuf>,
    max_words: Option<usize>,
) -> i32 {
    let ws = resolve_dir(&workspace);
    let cfg = load_config(LoadConfigOptions {
        capsule_override: capsule.as_deref(),
        workspace: Some(&ws),
        max_words_override: max_words,
        ..Default::default()
    });
    let tr = transcript
        .map(|s| expand_tilde(&s))
        .or_else(|| discover_latest_transcript(Some(&ws), 25, false));

    let mut inp = CapsuleInput::new(ws, "manual:build");
    inp.question_text = question;
    inp.transcript_path = tr;
    inp.extra_files = files;

    let cap_arg = if cfg.capsule_explicit {
        Some(cfg.capsule_path.as_path())
    } else {
        None
    };

    match build_capsule(inp, cap_arg, cfg.clamped_max_words()) {
        Ok(res) => {
            println!(
                "Built capsule -> {} ({} words, {:.1}ms, redacted={}, files={}, arch={})",
                res.capsule_path.display(),
                res.word_count,
                res.build_ms,
                res.redaction_count,
                res.targeted_files.len(),
                res.arch_source
            );
            0
        }
        Err(e) => {
            eprintln!("[ag-sidekick] failed to build capsule: {e}");
            1
        }
    }
}

fn cmd_status(as_json: bool, workspace: Option<PathBuf>, capsule: Option<PathBuf>) -> i32 {
    let ws = workspace.as_deref().map(resolve_dir);
    let cfg = load_config(LoadConfigOptions {
        capsule_override: capsule.as_deref(),
        workspace: ws.as_deref(),
        ..Default::default()
    });
    let capsule_path = cfg.capsule_path.clone();
    let meta_path = get_meta_path(&capsule_path);
    let exists = capsule_path.is_file();

    let meta: Value = if meta_path.is_file() {
        std::fs::read_to_string(&meta_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .filter(|v: &Value| v.is_object())
            .unwrap_or_else(|| json!({}))
    } else {
        json!({})
    };

    let word_count: usize = if exists {
        meta.get("word_count")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| {
                std::fs::read_to_string(&capsule_path)
                    .map(|s| count_words(&s))
                    .unwrap_or(0)
            })
    } else {
        0
    };

    let (provider, model, base_url) = resolve_provider_and_model(&cfg);
    let (creds_ok, _) = has_llm_credentials(&cfg);
    let global_hooks = get_global_hooks_path();
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let project_hooks = ws.as_deref().unwrap_or(&cwd).join(".agents").join("hooks.json");

    let updated = meta
        .get("timestamp")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let age = if exists {
        format_age(updated)
    } else {
        "none".to_string()
    };
    let trigger = meta.get("event").and_then(|v| v.as_str()).unwrap_or("");
    let ws_meta = meta.get("workspace").and_then(|v| v.as_str()).unwrap_or("");
    let redactions = meta
        .get("redaction_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let targeted: Vec<String> = meta
        .get("targeted_files")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let arch_source = meta
        .get("arch_source")
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    let build_ms = meta.get("build_ms").and_then(|v| v.as_f64());
    let q_preview = meta
        .get("question_preview")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let deep_model = if provider == "agy" {
        cfg.agy_deep_model.as_str()
    } else {
        model.as_str()
    };

    let clip_backend = detect_clipboard_backend();
    let notify_backend = detect_notify_backend();
    let popup_backend = detect_popup_backend(&cfg.terminal_cmd);
    let global_installed = hook_installed_in(&global_hooks);
    let project_installed = hook_installed_in(&project_hooks);

    let status_obj = json!({
        "version": VERSION,
        "capsule_path": capsule_path.to_string_lossy(),
        "capsule_exists": exists,
        "word_count": word_count,
        "within_budget": word_count < 2500,
        "updated": updated,
        "age": age,
        "trigger": trigger,
        "workspace": ws_meta,
        "redaction_count": redactions,
        "targeted_files": targeted,
        "arch_source": arch_source,
        "build_ms": build_ms,
        "question_preview": q_preview,
        "backends": {
            "clipboard": clip_backend,
            "notify": notify_backend,
            "popup": popup_backend,
        },
        "llm": {
            "provider": provider,
            "model": model,
            "deep_model": deep_model,
            "base_url": base_url,
            "credentials_configured": creds_ok,
        },
        "hooks": {
            "global_path": global_hooks.to_string_lossy(),
            "global_installed": global_installed,
            "project_path": project_hooks.to_string_lossy(),
            "project_installed": project_installed,
        }
    });

    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&status_obj).unwrap_or_else(|_| "{}".to_string())
        );
        return 0;
    }

    let budget_badge = if word_count < 2500 {
        "OK (<2500w)"
    } else {
        "OVER BUDGET"
    };
    println!("ag-sidekick v{VERSION} (Pure Rust)");
    println!(
        "  Capsule:    {} ({})",
        capsule_path.display(),
        if exists { "present" } else { "not built yet" }
    );
    if exists {
        let ms_note = build_ms
            .map(|ms| format!(" | built in {ms}ms"))
            .unwrap_or_default();
        println!("  Size:       {word_count} words [{budget_badge}]{ms_note}");
        println!(
            "  Updated:    {age} ({})",
            if trigger.is_empty() {
                "unknown"
            } else {
                trigger
            }
        );
        println!(
            "  Workspace:  {}",
            if ws_meta.is_empty() {
                "unknown"
            } else {
                ws_meta
            }
        );
        println!("  Redactions: {redactions}");
        println!("  Arch Graph: {arch_source}");
        println!(
            "  Files:      {}",
            if targeted.is_empty() {
                "(none)".to_string()
            } else {
                targeted.join(", ")
            }
        );
        if !q_preview.is_empty() {
            println!("  Question:   {q_preview}");
        }
    }
    println!(
        "  Backends:   clipboard={}, notify={}, popup={popup_backend}",
        clip_backend.unwrap_or("none"),
        notify_backend.unwrap_or("none"),
    );
    let deep_note = if provider == "agy" {
        format!(" (deep: {})", cfg.agy_deep_model)
    } else {
        String::new()
    };
    println!(
        "  Mode B LLM: {provider}/{model}{deep_note} ({})",
        if creds_ok { "ready" } else { "API key not set" }
    );
    println!(
        "  Hooks:      global={}, project={}",
        if global_installed {
            "installed"
        } else {
            "not installed"
        },
        if project_installed {
            "installed"
        } else {
            "not installed"
        }
    );
    0
}

fn cmd_install_hooks(
    global_hooks: bool,
    project: PathBuf,
    command: Option<String>,
    uninstall: bool,
) -> i32 {
    let hooks_path = if global_hooks {
        get_global_hooks_path()
    } else {
        resolve_dir(&project).join(".agents").join("hooks.json")
    };

    let mut existing = serde_json::Map::new();
    if hooks_path.is_file() {
        let raw = match std::fs::read_to_string(&hooks_path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("[ag-sidekick] failed to read {}: {e}", hooks_path.display());
                return 1;
            }
        };
        let parsed: Value = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(e) => {
                eprintln!(
                    "[ag-sidekick] failed to parse existing {}: {e}",
                    hooks_path.display()
                );
                return 1;
            }
        };
        match parsed.as_object() {
            Some(map) => existing = map.clone(),
            None => {
                eprintln!(
                    "[ag-sidekick] existing {} must contain a JSON object.",
                    hooks_path.display()
                );
                return 1;
            }
        }
    }

    if uninstall {
        if existing.remove(HOOK_ENTRY_KEY).is_some() {
            let content = format!(
                "{}\n",
                serde_json::to_string_pretty(&Value::Object(existing)).unwrap_or_default()
            );
            if let Err(e) = atomic_write_text(&hooks_path, &content) {
                eprintln!("[ag-sidekick] failed to write {}: {e}", hooks_path.display());
                return 1;
            }
            println!("Removed '{HOOK_ENTRY_KEY}' from {}", hooks_path.display());
        } else {
            println!("'{HOOK_ENTRY_KEY}' was not present in {}", hooks_path.display());
        }
        return 0;
    }

    let hook_cmd = if let Some(custom) = command {
        custom
    } else if let Ok(found) = which::which("ag-sidekick-hook") {
        let s = found.to_string_lossy().into_owned();
        if s.contains(' ') {
            format!("\"{s}\"")
        } else {
            s
        }
    } else if let Ok(exe) = env::current_exe() {
        let sibling = exe.with_file_name(if cfg!(windows) {
            "ag-sidekick-hook.exe"
        } else {
            "ag-sidekick-hook"
        });
        if sibling.is_file() {
            let s = sibling.to_string_lossy().into_owned();
            if s.contains(' ') {
                format!("\"{s}\"")
            } else {
                s
            }
        } else {
            let s = exe.to_string_lossy().into_owned();
            if s.contains(' ') {
                format!("\"{s}\" hook")
            } else {
                format!("{s} hook")
            }
        }
    } else {
        "ag-sidekick-hook".to_string()
    };

    existing.insert(
        HOOK_ENTRY_KEY.to_string(),
        json!({
            "PreToolUse": [
                {
                    "matcher": "ask_question|ask_user|request_user_input",
                    "hooks": [
                        {
                            "type": "command",
                            "command": hook_cmd,
                            "timeout": 5
                        }
                    ]
                }
            ],
            "Stop": [
                {
                    "type": "command",
                    "command": hook_cmd,
                    "timeout": 5
                }
            ]
        }),
    );

    let content = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(existing)).unwrap_or_default()
    );
    if let Err(e) = atomic_write_text(&hooks_path, &content) {
        eprintln!("[ag-sidekick] failed to write {}: {e}", hooks_path.display());
        return 1;
    }
    println!(
        "Installed '{HOOK_ENTRY_KEY}' into {} (command: {hook_cmd})",
        hooks_path.display()
    );
    0
}

fn main() {
    let cli = Cli::parse();
    let code = match cli.command {
        Commands::Hook => run_hook_stdio(),
        Commands::Build {
            workspace,
            transcript,
            question,
            files,
            capsule,
            max_words,
        } => cmd_build(workspace, transcript, question, files, capsule, max_words),
        Commands::Watch {
            workspace,
            transcript,
            interval,
            once,
            capsule,
        } => {
            let ws = resolve_dir(&workspace);
            let cfg = load_config(LoadConfigOptions {
                capsule_override: capsule.as_deref(),
                workspace: Some(&ws),
                ..Default::default()
            });
            let tr = transcript.map(|s| expand_tilde(&s));
            let cap_arg = if cfg.capsule_explicit {
                Some(cfg.capsule_path.clone())
            } else {
                None
            };
            watch_loop(ws, tr, cap_arg, interval, once, cfg.clamped_max_words())
        }
        Commands::Wrap {
            workspace,
            capsule,
            mut command,
        } => {
            let ws = resolve_dir(&workspace);
            let cfg = load_config(LoadConfigOptions {
                capsule_override: capsule.as_deref(),
                workspace: Some(&ws),
                ..Default::default()
            });
            if command.first().map(String::as_str) == Some("--") {
                command.remove(0);
            }
            if command.is_empty() {
                command.push("agy".to_string());
            }
            let cap_arg = if cfg.capsule_explicit {
                Some(cfg.capsule_path.as_path())
            } else {
                None
            };
            run_pty_wrap(&command, &ws, cap_arg, cfg.clamped_max_words())
        }
        Commands::Copy {
            lang,
            refresh,
            stdout,
            no_notify,
            workspace,
            capsule,
        } => {
            let ws = workspace.as_deref().map(resolve_dir);
            let mut cfg = load_config(LoadConfigOptions {
                capsule_override: capsule.as_deref(),
                workspace: ws.as_deref(),
                lang_override: lang.as_deref(),
                ..Default::default()
            });
            run_copy_mode(&mut cfg, refresh, stdout, !no_notify, ws.as_deref())
        }
        Commands::Ask {
            question,
            popup,
            inline,
            model,
            deep_model,
            provider,
            base_url,
            lang,
            refresh,
            auto,
            no_auto,
            workspace,
            capsule,
        } => {
            let ws = workspace.as_deref().map(resolve_dir);
            let mut cfg = load_config(LoadConfigOptions {
                capsule_override: capsule.as_deref(),
                workspace: ws.as_deref(),
                lang_override: lang.as_deref(),
                provider_override: provider.as_deref(),
                model_override: model.as_deref(),
                deep_model_override: deep_model.as_deref(),
                base_url_override: base_url.as_deref(),
                ..Default::default()
            });

            let in_popup = env::var("AG_SIDEKICK_IN_POPUP").as_deref() == Ok("1");
            let is_tty = crossterm::tty::IsTty::is_tty(&io::stdin());
            let in_tmux = env::var("TMUX")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
                && which::which("tmux").is_ok();

            let should_popup = !inline
                && !in_popup
                && (popup
                    || in_tmux
                    || (!is_tty && detect_popup_backend(&cfg.terminal_cmd) != "inline"));

            if should_popup {
                let exe = which::which("ag-sidekick")
                    .or_else(|_| env::current_exe().map_err(|_| which::Error::CannotFindBinaryPath))
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| "ag-sidekick".to_string());
                let mut re_cmd = vec![exe, "ask".to_string(), "--inline".to_string()];
                if let Some(ref cap) = capsule {
                    let resolved = resolve_dir(&expand_tilde(&cap.to_string_lossy()));
                    re_cmd.push("--capsule".into());
                    re_cmd.push(resolved.to_string_lossy().into_owned());
                }
                if let Some(ref l) = lang {
                    re_cmd.push("--lang".into());
                    re_cmd.push(l.clone());
                }
                if let Some(ref p) = provider {
                    re_cmd.push("--provider".into());
                    re_cmd.push(p.clone());
                }
                if let Some(ref m) = model {
                    re_cmd.push("--model".into());
                    re_cmd.push(m.clone());
                }
                if let Some(ref dm) = deep_model {
                    re_cmd.push("--deep-model".into());
                    re_cmd.push(dm.clone());
                }
                if let Some(ref bu) = base_url {
                    re_cmd.push("--base-url".into());
                    re_cmd.push(bu.clone());
                }
                if let Some(ref w) = ws {
                    re_cmd.push("--workspace".into());
                    re_cmd.push(w.to_string_lossy().into_owned());
                }
                if refresh {
                    re_cmd.push("--refresh".into());
                }
                if auto {
                    re_cmd.push("--auto".into());
                }
                if !question.is_empty() {
                    re_cmd.push("--".into());
                    re_cmd.push(question.join(" "));
                }

                let (ok, backend) =
                    launch_popup(&re_cmd, "ag-sidekick (Read-Only)", &cfg.terminal_cmd);
                if ok {
                    if backend != "tmux" {
                        let _ = writeln!(
                            io::stderr(),
                            "[ag-sidekick] opened read-only popup via {backend}"
                        );
                    }
                    std::process::exit(0);
                }
                let _ = writeln!(
                    io::stderr(),
                    "[ag-sidekick] popup ({backend}) unavailable, falling back to inline TUI."
                );
            }

            let initial_q = question.join(" ").trim().to_string();
            let auto_explain = auto && !no_auto;
            tui::run_ask_tui(&mut cfg, &initial_q, refresh, auto_explain, ws.as_deref())
        }
        Commands::Status {
            json,
            workspace,
            capsule,
        } => cmd_status(json, workspace, capsule),
        Commands::InstallHooks {
            global_hooks,
            project,
            command,
            uninstall,
        } => cmd_install_hooks(global_hooks, project, command, uninstall),
    };

    std::process::exit(code);
}
