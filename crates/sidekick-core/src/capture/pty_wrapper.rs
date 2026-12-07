//! Cross-platform transparent PTY wrapper powered by `portable-pty`
//! (supports Linux/macOS PTY AND Windows ConPTY!).

use crate::capsule::builder::{build_capsule, CapsuleInput};
use crate::capsule::transcript::discover_latest_transcript;
use crossterm::terminal;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use regex::Regex;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn ansi_escape_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[()][A-Z0-9]|[@-Z\\-_])")
            .unwrap()
    })
}

fn option_line_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\s*(?:[›❯▶►●○◉◯•*]\s+|\(?[A-Da-d1-4][.)]\s+|\[\s*[xX ]?\s*\]\s+)").unwrap()
    })
}

fn yes_no_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[[yY]/[nN]\]|\[[nN]/[yY]\]|\(yes/no\)").unwrap())
}

/// Remove ANSI/VT100 escape sequences from a shadow copy of terminal output.
pub fn strip_ansi(text: &str) -> String {
    ansi_escape_re()
        .replace_all(text, "")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}

/// Detect an interactive question + options block in recent terminal output.
pub fn detect_prompt_block(clean_text: &str) -> String {
    let lines: Vec<&str> = clean_text
        .lines()
        .map(str::trim_end)
        .filter(|ln| !ln.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return String::new();
    }
    let tail_start = lines.len().saturating_sub(24);
    let tail = &lines[tail_start..];
    let option_indices: Vec<usize> = tail
        .iter()
        .enumerate()
        .filter_map(|(i, ln)| option_line_re().is_match(ln).then_some(i))
        .collect();
    let has_question = tail.iter().any(|ln| ln.contains('?'));
    let yn_tail_start = tail.len().saturating_sub(4);
    let has_yn = tail[yn_tail_start..]
        .iter()
        .any(|ln| yes_no_re().is_match(ln));

    if option_indices.len() >= 2 && has_question {
        let start = option_indices[0].saturating_sub(4);
        return tail[start..].join("\n").trim().to_string();
    }
    if has_yn {
        let start = tail.len().saturating_sub(6);
        return tail[start..].join("\n").trim().to_string();
    }
    String::new()
}

struct RawModeGuard(bool);
impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if self.0 {
            let _ = terminal::disable_raw_mode();
        }
    }
}

/// Run `command` inside a transparent cross-platform PTY (POSIX PTY / Windows ConPTY)
/// that passively builds `ag_capsule.md` on detected interactive prompts.
pub fn run_pty_wrap(
    command: &[String],
    workspace: &Path,
    capsule_path: Option<&Path>,
    max_words: usize,
) -> i32 {
    let Some((exe, args)) = command.split_first() else {
        let _ = writeln!(io::stderr(), "[ag-sidekick] no command provided to wrap.");
        return 2;
    };

    let ws = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let (cols, rows) = terminal::size().unwrap_or((100, 32));

    let pty_system = native_pty_system();
    let pair = match pty_system.openpty(PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] failed to open PTY: {e}");
            return 1;
        }
    };

    let mut cmd_builder = CommandBuilder::new(exe);
    cmd_builder.args(args);
    cmd_builder.cwd(&ws);

    let mut child = match pair.slave.spawn_command(cmd_builder) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] failed to launch `{exe}`: {e}");
            return 127;
        }
    };
    drop(pair.slave);

    let is_tty = crossterm::tty::IsTty::is_tty(&io::stdin());
    let _raw_guard = if is_tty && terminal::enable_raw_mode().is_ok() {
        RawModeGuard(true)
    } else {
        RawModeGuard(false)
    };

    let mut reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] PTY reader error: {e}");
            return 1;
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(w) => Arc::new(Mutex::new(w)),
        Err(e) => {
            let _ = writeln!(io::stderr(), "[ag-sidekick] PTY writer error: {e}");
            return 1;
        }
    };

    // Forward stdin -> PTY master
    if is_tty {
        let writer_in = Arc::clone(&writer);
        std::thread::spawn(move || {
            let mut stdin = io::stdin();
            let mut buf = [0u8; 1024];
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut w) = writer_in.lock() {
                    if w.write_all(&buf[..n]).is_err() {
                        break;
                    }
                    let _ = w.flush();
                }
            }
        });
    }

    // Stream PTY master -> stdout while sniffing prompts in a ring buffer
    let cap_owned: Option<PathBuf> = capsule_path.map(Path::to_path_buf);
    let mut ring_buf: Vec<u8> = Vec::with_capacity(32768);
    let mut last_build = Instant::now() - Duration::from_secs(5);
    let mut last_prompt_sig = String::new();
    let mut buf = [0u8; 4096];
    let mut stdout = io::stdout();

    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        let _ = stdout.write_all(&buf[..n]);
        let _ = stdout.flush();

        ring_buf.extend_from_slice(&buf[..n]);
        if ring_buf.len() > 32768 {
            let drain = ring_buf.len() - 32768;
            ring_buf.drain(..drain);
        }

        if last_build.elapsed() >= Duration::from_millis(1500) {
            let clean = strip_ansi(&String::from_utf8_lossy(&ring_buf));
            let detected = detect_prompt_block(&clean);
            if !detected.is_empty() && detected != last_prompt_sig {
                last_prompt_sig = detected.clone();
                last_build = Instant::now();
                let ws_bg = ws.clone();
                let cap_bg = cap_owned.clone();
                std::thread::spawn(move || {
                    let tr = discover_latest_transcript(Some(&ws_bg), 25, false);
                    let mut inp = CapsuleInput::new(ws_bg, "pty:prompt_detected");
                    inp.question_text = detected;
                    inp.transcript_path = tr;
                    let _ = build_capsule(inp, cap_bg.as_deref(), max_words);
                });
            }
        }
    }

    match child.wait() {
        Ok(status) => status.exit_code() as i32,
        Err(_) => 1,
    }
}
