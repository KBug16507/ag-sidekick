//! Cross-platform clipboard adapter:
//! - Linux: Wayland `wl-copy` / X11 `xclip` / `xsel` (with DEVNULL stdio so daemon forks never block)
//! - macOS: `pbcopy`
//! - Windows: native Win32 UTF-16 via `clipboard-win` (<1ms, zero PowerShell overhead)

/// Detect the preferred available clipboard backend for the current OS/display.
pub fn detect_clipboard_backend() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        if which::which("pbcopy").is_ok() {
            return Some("pbcopy");
        }
        None
    }

    #[cfg(target_os = "windows")]
    {
        Some("win32")
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_wayland = std::env::var("WAYLAND_DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);
        let has_x11 = std::env::var("DISPLAY")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false);

        if has_wayland && which::which("wl-copy").is_ok() {
            return Some("wl-copy");
        }
        if has_x11 {
            if which::which("xclip").is_ok() {
                return Some("xclip");
            }
            if which::which("xsel").is_ok() {
                return Some("xsel");
            }
        }
        if which::which("wl-copy").is_ok() {
            return Some("wl-copy");
        }
        if which::which("xclip").is_ok() {
            return Some("xclip");
        }
        if which::which("xsel").is_ok() {
            return Some("xsel");
        }
        None
    }
}

/// Copy UTF-8 text to the system clipboard.
/// Returns `Ok(backend_name)` on success or `Err(reason)` on failure.
pub fn copy_to_clipboard(text: &str) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        clipboard_win::set_clipboard_string(text)
            .map(|_| "win32".to_string())
            .map_err(|e| format!("win32 clipboard failed: {e}"))
    }

    #[cfg(not(target_os = "windows"))]
    {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let backend = detect_clipboard_backend().ok_or_else(|| {
            "No clipboard backend found (install wl-clipboard, xclip, or xsel).".to_string()
        })?;

        let mut cmd = match backend {
            "wl-copy" => Command::new("wl-copy"),
            "xclip" => {
                let mut c = Command::new("xclip");
                c.args(["-selection", "clipboard"]);
                c
            }
            "xsel" => {
                let mut c = Command::new("xsel");
                c.args(["--clipboard", "--input"]);
                c
            }
            "pbcopy" => Command::new("pbcopy"),
            other => return Err(format!("Unsupported clipboard backend: {other}")),
        };

        // CRITICAL: Redirect stdout/stderr to null because wl-copy and xclip fork
        // background daemons that inherit pipe FDs and would hang wait().
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{backend} failed to spawn: {e}"))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| format!("{backend} write failed: {e}"))?;
        }

        let status = child
            .wait()
            .map_err(|e| format!("{backend} wait failed: {e}"))?;

        if status.success() {
            Ok(backend.to_string())
        } else {
            Err(format!(
                "{backend} exited with code {}",
                status.code().unwrap_or(-1)
            ))
        }
    }
}
