//! Cross-platform desktop notification adapter (`notify-send`, `osascript`, clean Windows fallback).

/// Detect available desktop notification backend.
pub fn detect_notify_backend() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        if which::which("osascript").is_ok() {
            return Some("osascript");
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        None
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if which::which("notify-send").is_ok() {
            return Some("notify-send");
        }
        None
    }
}

#[cfg(target_os = "macos")]
fn escape_applescript(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}

/// Send a brief desktop notification. Never panics; returns `true` if dispatched cleanly.
pub fn send_notification(title: &str, body: &str, app_name: &str, urgency: &str) -> bool {
    let Some(backend) = detect_notify_backend() else {
        return false;
    };

    #[cfg(target_os = "windows")]
    {
        let _ = (title, body, app_name, urgency, backend);
        false
    }

    #[cfg(target_os = "macos")]
    {
        use std::process::{Command, Stdio};
        let _ = (app_name, urgency, backend);
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            escape_applescript(body),
            escape_applescript(title)
        );
        Command::new("osascript")
            .args(["-e", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use std::path::PathBuf;
        use std::process::{Command, Stdio};

        if backend != "notify-send" {
            return false;
        }
        let mut cmd = Command::new("notify-send");
        cmd.args(["-a", app_name, "-u", urgency, "-t", "3500", title, body])
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let has_dbus = std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        if !has_dbus {
            let uid = unsafe { libc::geteuid() };
            let bus = PathBuf::from(std::path::MAIN_SEPARATOR.to_string())
                .join("run")
                .join("user")
                .join(uid.to_string())
                .join("bus");
            if bus.exists() {
                cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", bus.display()));
            }
        }

        cmd.status().map(|s| s.success()).unwrap_or(false)
    }
}
