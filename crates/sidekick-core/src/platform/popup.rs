//! Cross-platform popup window / `tmux display-popup` launcher for Mode B.

use std::env;
use std::process::{Command, Stdio};

#[cfg(all(unix, not(target_os = "macos")))]
const LINUX_TERMINALS: &[&str] = &[
    "kitty",
    "foot",
    "alacritty",
    "ghostty",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "xterm",
];

/// Detect the best available popup backend: `tmux`, custom terminal, OS terminal, or `inline`.
pub fn detect_popup_backend(terminal_override: &str) -> String {
    let in_tmux = env::var("TMUX")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    if in_tmux && which::which("tmux").is_ok() {
        return "tmux".to_string();
    }

    let env_term = env::var("AG_SIDEKICK_TERMINAL").unwrap_or_default();
    let ov = if !terminal_override.trim().is_empty() {
        terminal_override.trim()
    } else {
        env_term.trim()
    };
    if !ov.is_empty() {
        return format!("custom:{ov}");
    }

    #[cfg(target_os = "macos")]
    {
        if which::which("osascript").is_ok() {
            return "osascript".to_string();
        }
        return "inline".to_string();
    }

    #[cfg(windows)]
    {
        if which::which("wt.exe").is_ok() || which::which("wt").is_ok() {
            return "wt".to_string();
        }
        return "cmd".to_string();
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_display = env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
            || env::var("DISPLAY")
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false);
        if has_display {
            for term in LINUX_TERMINALS {
                if which::which(term).is_ok() {
                    return (*term).to_string();
                }
            }
        }
        "inline".to_string()
    }
}

fn shell_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    if arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '=' | '@'))
    {
        return arg.to_string();
    }
    format!("'{}'", arg.replace('\'', "'\"'\"'"))
}

fn split_simple_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn build_terminal_argv(backend: &str, command: &[String], title: &str) -> Vec<String> {
    if let Some(custom) = backend.strip_prefix("custom:") {
        let mut argv = split_simple_args(custom);
        argv.extend(command.iter().cloned());
        return argv;
    }

    match backend {
        "kitty" => {
            let mut argv = vec![
                "kitty".into(),
                "--class".into(),
                "ag-sidekick-popup".into(),
                "--title".into(),
                title.into(),
                "-o".into(),
                "initial_window_width=100c".into(),
                "-o".into(),
                "initial_window_height=34c".into(),
                "--".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "foot" => {
            let mut argv = vec![
                "foot".into(),
                "--app-id".into(),
                "ag-sidekick-popup".into(),
                "--title".into(),
                title.into(),
                "-W".into(),
                "100x34".into(),
                "--".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "alacritty" => {
            let mut argv = vec![
                "alacritty".into(),
                "--class".into(),
                "ag-sidekick-popup".into(),
                "--title".into(),
                title.into(),
                "-e".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "ghostty" => {
            let mut argv = vec![
                "ghostty".into(),
                format!("--title={title}"),
                "-e".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "wezterm" => {
            let mut argv = vec![
                "wezterm".into(),
                "start".into(),
                "--class".into(),
                "ag-sidekick-popup".into(),
                "--".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "gnome-terminal" => {
            let mut argv = vec!["gnome-terminal".into(), "--title".into(), title.into(), "--".into()];
            argv.extend(command.iter().cloned());
            argv
        }
        "konsole" => {
            let mut argv = vec!["konsole".into(), "--title".into(), title.into(), "-e".into()];
            argv.extend(command.iter().cloned());
            argv
        }
        "xterm" => {
            let mut argv = vec![
                "xterm".into(),
                "-T".into(),
                title.into(),
                "-geometry".into(),
                "100x34".into(),
                "-e".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "wt" => {
            let mut argv = vec![
                "wt.exe".into(),
                "new-tab".into(),
                "--title".into(),
                title.into(),
                "--".into(),
            ];
            argv.extend(command.iter().cloned());
            argv
        }
        "cmd" => {
            let safe_title = if title.contains(' ') {
                title.to_string()
            } else {
                format!("{title} ")
            };
            let mut argv = vec!["cmd".into(), "/c".into(), "start".into(), safe_title];
            argv.extend(command.iter().cloned());
            argv
        }
        _ => command.to_vec(),
    }
}

/// Launch `command` inside a tmux popup or dedicated floating terminal window.
pub fn launch_popup(
    command: &[String],
    title: &str,
    terminal_override: &str,
) -> (bool, String) {
    let backend = detect_popup_backend(terminal_override);
    if backend == "inline" {
        return (false, "inline".to_string());
    }

    if backend == "tmux" {
        let joined: String = command
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        let inner = format!("env AG_SIDEKICK_IN_POPUP=1 {joined}");
        let status = Command::new("tmux")
            .args([
                "display-popup",
                "-E",
                "-w",
                "86%",
                "-h",
                "82%",
                "-T",
                &format!(" {title} "),
                &inner,
            ])
            .env("AG_SIDEKICK_IN_POPUP", "1")
            .status();
        return match status {
            Ok(s) => (s.success(), "tmux".to_string()),
            Err(e) => (false, format!("tmux popup failed: {e}")),
        };
    }

    if backend == "osascript" {
        let joined: String = command
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");
        let shell_cmd = format!("env AG_SIDEKICK_IN_POPUP=1 {joined}");
        let escaped = shell_cmd.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("tell application \"Terminal\" to do script \"{escaped}\"");
        let status = Command::new("osascript")
            .args(["-e", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return match status {
            Ok(s) => (s.success(), "osascript".to_string()),
            Err(e) => (false, format!("osascript failed: {e}")),
        };
    }

    let argv = build_terminal_argv(&backend, command, title);
    let Some((exe, args)) = argv.split_first() else {
        return (false, "empty popup command".to_string());
    };

    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env("AG_SIDEKICK_IN_POPUP", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    match cmd.spawn() {
        Ok(_) => (true, backend),
        Err(e) => (false, format!("{backend} launch failed: {e}")),
    }
}
