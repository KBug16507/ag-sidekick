//! Lightweight incremental `transcript.jsonl` watcher for Antigravity CLI & Desktop.

use crate::capsule::builder::{build_capsule, CapsuleInput, CapsuleResult};
use crate::capsule::transcript::{
    discover_latest_transcript, extract_active_question_from_steps, format_ask_question_payload,
    is_ask_tool_name, is_subagent_transcript, read_tail_steps,
};
use crate::platform::paths::get_workspace_capsule_path;
use serde_json::Value;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
struct FileCursor {
    path: PathBuf,
    file_id: u64,
    offset: u64,
}

fn file_identity(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

pub struct TranscriptWatcher {
    pub workspace: PathBuf,
    pub fixed_transcript: Option<PathBuf>,
    explicit_capsule_path: Option<PathBuf>,
    pub capsule_path: PathBuf,
    pub max_words: usize,
    cursor: Option<FileCursor>,
}

impl TranscriptWatcher {
    pub fn new(
        workspace: PathBuf,
        transcript_path: Option<PathBuf>,
        capsule_path: Option<PathBuf>,
        max_words: usize,
    ) -> Self {
        let display_cap = capsule_path
            .clone()
            .unwrap_or_else(|| get_workspace_capsule_path(&workspace));
        Self {
            workspace,
            fixed_transcript: transcript_path,
            explicit_capsule_path: capsule_path,
            capsule_path: display_cap,
            max_words,
            cursor: None,
        }
    }

    fn active_transcript(&self) -> Option<PathBuf> {
        if let Some(ref fixed) = self.fixed_transcript {
            return if fixed.is_file() {
                Some(fixed.clone())
            } else {
                None
            };
        }
        discover_latest_transcript(Some(&self.workspace), 25, false)
    }

    fn complete_line_end_offset(path: &Path, size: u64) -> u64 {
        if size == 0 {
            return 0;
        }
        let tail_len = size.min(65536);
        let Ok(mut f) = File::open(path) else {
            return size;
        };
        if f.seek(SeekFrom::Start(size - tail_len)).is_err() {
            return size;
        }
        let mut tail = vec![0u8; tail_len as usize];
        let n = f.read(&mut tail).unwrap_or(0);
        tail.truncate(n);
        if tail.ends_with(b"\n") {
            return size;
        }
        match tail.iter().rposition(|&b| b == b'\n') {
            Some(pos) => (size - tail_len) + pos as u64 + 1,
            None => {
                if tail_len == size {
                    0
                } else {
                    size - tail_len
                }
            }
        }
    }

    fn emit_capsule(
        &self,
        transcript: &Path,
        event: &str,
        question_text: &str,
    ) -> Option<CapsuleResult> {
        let conv_id = transcript
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        let mut inp = CapsuleInput::new(self.workspace.clone(), event.to_string());
        inp.question_text = question_text.to_string();
        inp.transcript_path = Some(transcript.to_path_buf());
        inp.conversation_id = conv_id;

        build_capsule(inp, self.explicit_capsule_path.as_deref(), self.max_words).ok()
    }

    /// Check for newly appended `PLANNER_RESPONSE` triggers and rebuild capsule if found.
    /// Partial trailing lines without `\n` are deferred until completed.
    pub fn poll_once(&mut self, build_if_new_file: bool) -> Option<CapsuleResult> {
        let transcript = self.active_transcript()?;
        if !transcript.is_file() || is_subagent_transcript(Some(&transcript)) {
            return None;
        }
        let meta = transcript.metadata().ok()?;
        let fid = file_identity(&meta);
        let size = meta.len();

        let needs_reset = match &self.cursor {
            None => true,
            Some(c) => c.path != transcript || c.file_id != fid || size < c.offset,
        };

        if needs_reset {
            let init_offset = Self::complete_line_end_offset(&transcript, size);
            self.cursor = Some(FileCursor {
                path: transcript.clone(),
                file_id: fid,
                offset: init_offset,
            });
            if !build_if_new_file {
                return None;
            }
            let steps = read_tail_steps(Some(&transcript), 131072);
            let (q_text, kind) = extract_active_question_from_steps(&steps);
            if !q_text.is_empty() {
                return self.emit_capsule(&transcript, &format!("watch:{kind}"), &q_text);
            }
            return None;
        }

        let cur_offset = self.cursor.as_ref().unwrap().offset;
        if size == cur_offset {
            return None;
        }

        let mut file = File::open(&transcript).ok()?;
        file.seek(SeekFrom::Start(cur_offset)).ok()?;
        let to_read = (size - cur_offset) as usize;
        let mut chunk = vec![0u8; to_read];
        let n = file.read(&mut chunk).ok()?;
        chunk.truncate(n);

        let last_nl = chunk.iter().rposition(|&b| b == b'\n')?;
        let complete = &chunk[..=last_nl];
        if let Some(ref mut c) = self.cursor {
            c.offset += complete.len() as u64;
        }

        let decoded = String::from_utf8_lossy(complete);
        let mut latest_trigger: Option<(String, String)> = None;

        for line in decoded.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(step) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            if step.get("type").and_then(|v| v.as_str()) != Some("PLANNER_RESPONSE") {
                continue;
            }
            let calls = step
                .get("tool_calls")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            for call in &calls {
                if let Some(obj) = call.as_object() {
                    let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    if is_ask_tool_name(name) {
                        let formatted =
                            format_ask_question_payload(obj.get("args").and_then(|v| v.as_object()));
                        if !formatted.is_empty() {
                            latest_trigger =
                                Some(("watch:ask_question".to_string(), formatted));
                        }
                    }
                }
            }

            if latest_trigger.is_none() && calls.is_empty() {
                let content = step
                    .get("content")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if !content.is_empty() {
                    latest_trigger =
                        Some(("watch:assistant_message".to_string(), content.to_string()));
                }
            }
        }

        if let Some((event, q_text)) = latest_trigger {
            return self.emit_capsule(&transcript, &event, &q_text);
        }
        None
    }
}

/// Run the incremental transcript watcher loop (or once with `once = true`).
pub fn watch_loop(
    workspace: PathBuf,
    transcript_path: Option<PathBuf>,
    capsule_path: Option<PathBuf>,
    interval_secs: f64,
    once: bool,
    max_words: usize,
) -> i32 {
    let mut watcher = TranscriptWatcher::new(workspace, transcript_path, capsule_path, max_words);
    let log_res = |res: &CapsuleResult| {
        let _ = writeln!(
            std::io::stderr(),
            "[ag-sidekick] capsule updated ({}w, {:.1}ms, redacted={}) -> {}",
            res.word_count,
            res.build_ms,
            res.redaction_count,
            res.capsule_path.display()
        );
    };

    if once {
        return match watcher.poll_once(true) {
            Some(res) => {
                log_res(&res);
                0
            }
            None => {
                let _ = writeln!(
                    std::io::stderr(),
                    "[ag-sidekick] no active Antigravity transcript found."
                );
                1
            }
        };
    }

    let _ = writeln!(
        std::io::stderr(),
        "[ag-sidekick] watching Antigravity transcripts (interval={interval_secs}s, capsule={}) — Ctrl+C to stop",
        watcher.capsule_path.display()
    );

    if let Some(res) = watcher.poll_once(true) {
        log_res(&res);
    }

    let sleep_dur = Duration::from_secs_f64(interval_secs.max(0.1));
    loop {
        std::thread::sleep(sleep_dur);
        if let Some(res) = watcher.poll_once(true) {
            log_res(&res);
        }
    }
}
