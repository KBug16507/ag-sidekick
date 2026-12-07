//! Persistent pre-warmed Antigravity CLI (`agy`) `stream-json` backend.
//!
//! Guarantees:
//! - Zero external API key required using the user's signed-in `agy`.
//! - Background pre-warming while the user types so Turn 1 feels fast and Turn 2+ hits prompt cache.
//! - Strict Read-Only enforcement via `--settings` permissions (0 tools in fast mode; `read_file(*)` only in `/deep`).
//! - Loop guard (`AG_SIDEKICK_INTERNAL=1`) so child `agy` hooks never overwrite `ag_capsule.md`.
//! - Continuous background stderr drain (zero pipe deadlock) + immediate `init` `conversation_id` capture
//!   + clean worker reset on abort/timeout + detached zero-trace cleanup (`agy conversations clean --yes <ids...>`).

use crate::explain::llm::LlmError;
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const FALLBACK_AGY_MODELS: &[(&str, &str)] = &[
    (
        "gemini-4-hydrogen-low",
        "Gemini 4 Hydrogen (Low) — fastest/lightest",
    ),
    ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"),
    (
        "gemini-4-carbon-low",
        "Gemini 4 Carbon (Low) — balanced /deep default",
    ),
    ("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
    (
        "gemini-4-neon-low",
        "Gemini 4 Neon (Low) — deep reasoning",
    ),
    ("claude-sonnet-5-5-low", "Claude Sonnet 5.5 (Low)"),
];

/// Build strict Read-Only `--settings` JSON for the sidekick `agy` worker.
pub fn build_agy_settings(deep: bool) -> String {
    let policy = if deep {
        json!({
            "notifications": false,
            "toolPermission": "request-review",
            "permissions": {
                "allow": ["read_file(*)"],
                "deny": [
                    "write_file(*)",
                    "command(*)",
                    "execute_url(*)",
                    "download_url(*)",
                    "mcp(*)"
                ]
            }
        })
    } else {
        json!({
            "notifications": false,
            "toolPermission": "request-review",
            "permissions": {
                "deny": [
                    "write_file(*)",
                    "command(*)",
                    "read_file(*)",
                    "read_url(*)",
                    "execute_url(*)",
                    "download_url(*)",
                    "mcp(*)"
                ]
            }
        })
    };
    serde_json::to_string(&policy).unwrap_or_else(|_| "{}".to_string())
}

/// Parse `agy models` stdout lines (`<id>\t<label>`) into `(model_id, label)` pairs.
pub fn parse_agy_models_output(raw: &str) -> Vec<(String, String)> {
    let mut models = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for line in raw.lines() {
        let stripped = line.trim();
        if stripped.is_empty() || stripped.to_ascii_lowercase().starts_with("fetching ") {
            continue;
        }
        let (mid, label) = if let Some((a, b)) = stripped.split_once('\t') {
            (a.trim(), b.trim())
        } else {
            let mut parts = stripped.splitn(2, char::is_whitespace);
            let a = parts.next().unwrap_or("").trim();
            let b = parts.next().unwrap_or(a).trim();
            (a, b)
        };
        if mid.is_empty() || mid.starts_with('-') || !seen.insert(mid.to_string()) {
            continue;
        }
        let lbl = if label.is_empty() { mid } else { label };
        models.push((mid.to_string(), lbl.to_string()));
    }
    models
}

/// Fetch available models from `agy models`, falling back to `FALLBACK_AGY_MODELS`.
pub fn list_agy_models() -> Vec<(String, String)> {
    let Ok(agy_bin) = which::which("agy") else {
        return FALLBACK_AGY_MODELS
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect();
    };
    let output = Command::new(agy_bin)
        .arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    if let Ok(out) = output {
        if out.status.success() {
            let parsed = parse_agy_models_output(&String::from_utf8_lossy(&out.stdout));
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    FALLBACK_AGY_MODELS
        .iter()
        .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
        .collect()
}

/// Delete ephemeral sidekick conversations from Antigravity's local store.
pub fn cleanup_agy_conversations(conversation_ids: &[String], detached: bool) {
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for cid in conversation_ids {
        if !cid.is_empty() && seen.insert(cid.clone()) {
            unique.push(cid.clone());
        }
    }
    if unique.is_empty() {
        return;
    }
    let Ok(agy_bin) = which::which("agy") else {
        return;
    };
    let mut cmd = Command::new(agy_bin);
    cmd.args(["conversations", "clean", "--yes"])
        .args(&unique)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if detached {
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
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let _ = cmd.spawn();
    } else {
        let _ = cmd.status();
    }
}

struct WorkerState {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Option<mpsc::Receiver<Option<String>>>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
    reader_handle: Option<JoinHandle<()>>,
    stderr_handle: Option<JoinHandle<()>>,
    init_done: Arc<AtomicBool>,
    conversation_ids: Arc<Mutex<Vec<String>>>,
    turns_sent: usize,
    model: String,
    deep: bool,
    closed: bool,
}

/// Persistent, pre-warmed `agy --input-format stream-json --output-format stream-json` session.
#[derive(Clone)]
pub struct AgyStreamSession {
    workspace: PathBuf,
    timeout_seconds: f64,
    agy_bin: String,
    inner: Arc<Mutex<WorkerState>>,
}

impl AgyStreamSession {
    pub fn new(
        workspace: PathBuf,
        model: String,
        deep: bool,
        timeout_seconds: f64,
        agy_bin_override: Option<String>,
    ) -> Self {
        let agy_bin = agy_bin_override.unwrap_or_else(|| {
            which::which("agy")
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| "agy".to_string())
        });
        Self {
            workspace,
            timeout_seconds: timeout_seconds.max(15.0),
            agy_bin,
            inner: Arc::new(Mutex::new(WorkerState {
                child: None,
                stdin: None,
                rx: None,
                stderr_lines: Arc::new(Mutex::new(VecDeque::with_capacity(40))),
                reader_handle: None,
                stderr_handle: None,
                init_done: Arc::new(AtomicBool::new(false)),
                conversation_ids: Arc::new(Mutex::new(Vec::new())),
                turns_sent: 0,
                model,
                deep,
                closed: false,
            })),
        }
    }

    pub fn is_ready(&self) -> bool {
        let Ok(mut st) = self.inner.lock() else {
            return false;
        };
        if !st.init_done.load(Ordering::Relaxed) {
            return false;
        }
        match st.child.as_mut() {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        }
    }

    pub fn turns_sent(&self) -> usize {
        self.inner.lock().map(|s| s.turns_sent).unwrap_or(0)
    }

    pub fn conversation_ids(&self) -> Vec<String> {
        let Ok(st) = self.inner.lock() else {
            return Vec::new();
        };
        st.conversation_ids
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    fn record_event_metadata(
        line: &str,
        init_done: &AtomicBool,
        conv_ids: &Mutex<Vec<String>>,
    ) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return;
        }
        let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
            return;
        };
        let ev = obj.get("event").and_then(|v| v.as_str()).unwrap_or("");
        let cid = match ev {
            "init" => {
                init_done.store(true, Ordering::Relaxed);
                obj.get("conversation_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
            }
            "step_update" => obj
                .get("step_update")
                .and_then(|su| su.get("conversation_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim(),
            "result" => obj
                .get("result")
                .and_then(|r| r.get("conversation_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim(),
            _ => "",
        };
        if !cid.is_empty() {
            if let Ok(mut ids) = conv_ids.lock() {
                if !ids.iter().any(|existing| existing == cid) {
                    ids.push(cid.to_string());
                }
            }
        }
    }

    fn spawn_locked(&self, st: &mut WorkerState) -> Result<(), LlmError> {
        if st.closed {
            return Err(LlmError("Sidekick agy session is closed.".to_string()));
        }
        if let Some(ref mut c) = st.child {
            if matches!(c.try_wait(), Ok(None)) {
                return Ok(());
            }
        }

        if which::which(&self.agy_bin).is_err() && !Path::new(&self.agy_bin).is_file() {
            return Err(LlmError(
                "`agy` binary not found on PATH. Install Antigravity CLI or configure GEMINI_API_KEY."
                    .to_string(),
            ));
        }

        let settings_json = build_agy_settings(st.deep);
        let mut cmd = Command::new(&self.agy_bin);
        cmd.args([
            "--model",
            &st.model,
            "--disable-slash-commands",
            "--settings",
            &settings_json,
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear();

        // Copy env minus ANTIGRAVITY_* for strict isolation, plus AG_SIDEKICK_INTERNAL=1 loop guard
        for (k, v) in std::env::vars() {
            if !k.starts_with("ANTIGRAVITY_") {
                cmd.env(k, v);
            }
        }
        cmd.env("AG_SIDEKICK_INTERNAL", "1");

        if self.workspace.is_dir() {
            cmd.current_dir(&self.workspace);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| LlmError(format!("Failed to spawn `agy`: {e}")))?;

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let (tx, rx) = mpsc::channel::<Option<String>>();
        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(40)));
        let init_done = Arc::new(AtomicBool::new(false));

        let init_clone = Arc::clone(&init_done);
        let conv_clone = Arc::clone(&st.conversation_ids);
        let reader_handle = stdout.map(|out| {
            thread::spawn(move || {
                let reader = BufReader::new(out);
                for line in reader.lines().map_while(Result::ok) {
                    Self::record_event_metadata(&line, &init_clone, &conv_clone);
                    if tx.send(Some(line)).is_err() {
                        break;
                    }
                }
                let _ = tx.send(None);
            })
        });

        let stderr_clone = Arc::clone(&stderr_lines);
        let stderr_handle = stderr.map(|err| {
            thread::spawn(move || {
                let reader = BufReader::new(err);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(mut buf) = stderr_clone.lock() {
                        if buf.len() >= 40 {
                            buf.pop_front();
                        }
                        buf.push_back(line);
                    }
                }
            })
        });

        st.child = Some(child);
        st.stdin = stdin;
        st.rx = Some(rx);
        st.stderr_lines = stderr_lines;
        st.reader_handle = reader_handle;
        st.stderr_handle = stderr_handle;
        st.init_done = init_done;
        st.turns_sent = 0;

        Ok(())
    }

    fn stop_current_locked(st: &mut WorkerState) -> Option<JoinHandle<()>> {
        st.stdin.take(); // Closes child stdin (EOF)
        st.rx.take();
        st.init_done.store(false, Ordering::Relaxed);
        st.turns_sent = 0;

        if let Some(mut child) = st.child.take() {
            let deadline = Instant::now() + Duration::from_millis(1200);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                }
            }
        }
        st.stderr_handle.take();
        st.reader_handle.take()
    }

    /// Pre-spawn the `agy` worker in a background thread while the user types.
    pub fn start_async(&self) {
        let cloned = self.clone();
        thread::spawn(move || {
            if let Ok(mut st) = cloned.inner.lock() {
                if !st.closed {
                    let _ = cloned.spawn_locked(&mut st);
                }
            }
        });
    }

    /// Switch model and/or Read-Only `/deep` mode, resetting the worker cleanly.
    /// When `force == true`, always restarts the worker (used by `/reload`).
    pub fn switch(&self, model: Option<&str>, deep: Option<bool>, force: bool) {
        let reader = {
            let Ok(mut st) = self.inner.lock() else {
                return;
            };
            let new_model = model.unwrap_or(&st.model).to_string();
            let new_deep = deep.unwrap_or(st.deep);
            let alive = st
                .child
                .as_mut()
                .map(|c| matches!(c.try_wait(), Ok(None)))
                .unwrap_or(false);
            if !force && new_model == st.model && new_deep == st.deep && alive {
                return;
            }
            let handle = Self::stop_current_locked(&mut st);
            st.model = new_model;
            st.deep = new_deep;
            handle
        };
        if let Some(h) = reader {
            let _ = h.join();
        }
    }

    /// Send one user prompt to the warm `agy` stream-json session and invoke callbacks per chunk.
    pub fn send_turn<FC, FS>(
        &self,
        prompt: &str,
        cancel: &AtomicBool,
        mut on_chunk: FC,
        mut on_status: FS,
    ) -> Result<(), LlmError>
    where
        FC: FnMut(&str),
        FS: FnMut(&str),
    {
        let payload = serde_json::to_string(&json!({
            "event": "user",
            "message": {"content": prompt}
        }))
        .unwrap_or_default();

        let (rx, stderr_lines) = {
            let mut st = self
                .inner
                .lock()
                .map_err(|_| LlmError("agy session mutex poisoned".to_string()))?;
            self.spawn_locked(&mut st)?;
            if let Some(ref mut stdin) = st.stdin {
                if let Err(e) = writeln!(stdin, "{payload}").and_then(|_| stdin.flush()) {
                    Self::stop_current_locked(&mut st);
                    return Err(LlmError(format!("Failed to send prompt to `agy`: {e}")));
                }
            } else {
                return Err(LlmError("`agy` stdin unavailable".to_string()));
            }
            let rx = st
                .rx
                .take()
                .ok_or_else(|| LlmError("`agy` stdout receiver unavailable".to_string()))?;
            (rx, Arc::clone(&st.stderr_lines))
        };

        let deadline = Instant::now() + Duration::from_secs_f64(self.timeout_seconds);
        let mut emitted_delta = false;
        let mut turn_finished = false;
        let mut outcome: Result<(), LlmError> = Ok(());

        while !turn_finished {
            if cancel.load(Ordering::Relaxed) {
                outcome = Err(LlmError("stream interrupted".to_string()));
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                outcome = Err(LlmError(format!(
                    "`agy` timed out after {}s. Tip: check `agy mcp list` for hanging MCP servers, or press [c] to copy to clipboard.",
                    self.timeout_seconds as u64
                )));
                break;
            }
            let wait_for = (deadline - now).min(Duration::from_millis(120));
            let raw_line = match rx.recv_timeout(wait_for) {
                Ok(Some(line)) => line,
                Ok(None) => {
                    let err_tail: String = stderr_lines
                        .lock()
                        .map(|b| {
                            b.iter()
                                .cloned()
                                .collect::<Vec<_>>()
                                .join("\n")
                                .trim()
                                .chars()
                                .take(260)
                                .collect()
                        })
                        .unwrap_or_default();
                    let detail = if err_tail.is_empty() {
                        "Check `agy` login or model name.".to_string()
                    } else {
                        err_tail
                    };
                    outcome = Err(LlmError(format!("`agy` exited unexpectedly. {detail}")));
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    outcome = Err(LlmError("`agy` stdout channel disconnected.".to_string()));
                    break;
                }
            };

            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            let ev = obj.get("event").and_then(|v| v.as_str()).unwrap_or("");
            match ev {
                "init" => continue,
                "step_update" => {
                    let Some(su) = obj.get("step_update").and_then(|v| v.as_object()) else {
                        continue;
                    };
                    let stype = su.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
                    if stype == "agent_response" {
                        if let Some(delta) = su.get("text_delta").and_then(|v| v.as_str()) {
                            if !delta.is_empty() {
                                emitted_delta = true;
                                on_chunk(delta);
                            }
                        }
                    } else if stype == "tool"
                        && su.get("state").and_then(|v| v.as_str()) == Some("ACTIVE")
                    {
                        let tname = su
                            .get("tool_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool");
                        on_status(&format!("[deep read-only: {tname}...]"));
                    }
                }
                "result" => {
                    if let Some(res) = obj.get("result").and_then(|v| v.as_object()) {
                        let status = res
                            .get("status")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_ascii_uppercase();
                        if !status.is_empty() && status != "SUCCESS" {
                            let err_msg = res
                                .get("error")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("status={status}"));
                            outcome = Err(LlmError(format!("`agy` returned {status}: {err_msg}")));
                            break;
                        }
                        if !emitted_delta {
                            if let Some(final_text) = res.get("response").and_then(|v| v.as_str()) {
                                if !final_text.is_empty() {
                                    on_chunk(final_text);
                                }
                            }
                        }
                    }
                    turn_finished = true;
                }
                _ => {}
            }
        }

        if let Ok(mut st) = self.inner.lock() {
            if turn_finished {
                st.turns_sent += 1;
                st.rx = Some(rx);
            } else {
                Self::stop_current_locked(&mut st);
            }
        }

        outcome
    }

    /// Stop worker process and delete all ephemeral sidekick conversations.
    pub fn close(&self, clean_conversations: bool, detached_cleanup: bool) {
        let reader = {
            let Ok(mut st) = self.inner.lock() else {
                return;
            };
            st.closed = true;
            Self::stop_current_locked(&mut st)
        };
        if let Some(h) = reader {
            let _ = h.join();
        }
        let ids: Vec<String> = {
            let Ok(st) = self.inner.lock() else {
                return;
            };
            let mut guard = match st.conversation_ids.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            std::mem::take(&mut *guard)
        };
        if clean_conversations && !ids.is_empty() {
            cleanup_agy_conversations(&ids, detached_cleanup);
        }
    }
}
