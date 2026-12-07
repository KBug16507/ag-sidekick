//! Antigravity `transcript.jsonl` tail parser and bounded brain auto-discovery.

use crate::platform::paths::get_antigravity_brain_dirs;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

pub const ASK_TOOL_NAMES: &[&str] = &["ask_question", "ask_user", "request_user_input"];

const FILE_ARG_KEYS: &[&str] = &[
    "Path",
    "path",
    "file_path",
    "TargetFile",
    "FilePath",
    "ScriptPath",
    "filepath",
    "AbsolutePath",
];
const CMD_ARG_KEYS: &[&str] = &["CommandLine", "command", "cmd"];
const QUERY_ARG_KEYS: &[&str] = &["query", "Query", "pattern", "Pattern", "url", "Url"];

fn user_req_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<USER_REQUEST>\s*(.*?)\s*</USER_REQUEST>").unwrap())
}

fn exit_code_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"Command exited with code (\d+)").unwrap())
}

pub fn is_ask_tool_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ASK_TOOL_NAMES.contains(&lower.as_str())
}

/// Decode tool_call arg values that may be native JSON or JSON-encoded strings.
pub fn decode_arg_value(val: &Value) -> Value {
    let Some(s) = val.as_str() else {
        return val.clone();
    };
    let stripped = s.trim();
    if stripped.is_empty() {
        return Value::String(String::new());
    }
    if matches!(stripped.as_bytes()[0], b'"' | b'[' | b'{') {
        if let Ok(parsed) = serde_json::from_str::<Value>(stripped) {
            return parsed;
        }
    }
    val.clone()
}

/// Return `true` if the transcript belongs to a subagent or swarm worker.
pub fn is_subagent_transcript(transcript_path: Option<&Path>) -> bool {
    let Some(path) = transcript_path else {
        return false;
    };
    if !path.is_file() {
        return false;
    }
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut reader = BufReader::new(file.take(16384));
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).is_err() {
        return false;
    }
    let trimmed = first_line.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(step) = serde_json::from_str::<Value>(trimmed) else {
        return false;
    };
    let content = step
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    content.contains("<swarm_worker>") || content.contains("<SUBAGENT_TASK>")
}

/// Read the last `max_bytes` of a JSONL transcript and parse step objects.
pub fn read_tail_steps(transcript_path: Option<&Path>, max_bytes: u64) -> Vec<Value> {
    let Some(path) = transcript_path else {
        return Vec::new();
    };
    if !path.is_file() {
        return Vec::new();
    }
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(meta) = file.metadata() else {
        return Vec::new();
    };
    let size = meta.len();
    let mut raw_bytes = Vec::new();
    if size > max_bytes {
        if file.seek(SeekFrom::Start(size - max_bytes)).is_err() {
            return Vec::new();
        }
        let mut reader = BufReader::new(file);
        let mut discard = Vec::new();
        let _ = reader.read_until(b'\n', &mut discard);
        if reader.read_to_end(&mut raw_bytes).is_err() {
            return Vec::new();
        }
    } else if file.read_to_end(&mut raw_bytes).is_err() {
        return Vec::new();
    }

    let raw = String::from_utf8_lossy(&raw_bytes);
    let mut steps = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(obj) = serde_json::from_str::<Value>(trimmed) {
            if obj.is_object() {
                steps.push(obj);
            }
        }
    }
    steps
}

fn value_to_display_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Format an `ask_question` tool call payload verbatim with A/B/C option labels.
pub fn format_ask_question_payload(args: Option<&Map<String, Value>>) -> String {
    let Some(args) = args else {
        return String::new();
    };
    let mut blocks = Vec::new();

    if let Some(raw_q_val) = args.get("questions") {
        let decoded = decode_arg_value(raw_q_val);
        if let Some(arr) = decoded.as_array() {
            if !arr.is_empty() {
                let total = arr.len();
                for (idx, item) in arr.iter().enumerate() {
                    let Some(obj) = item.as_object() else {
                        continue;
                    };
                    let q_text = obj
                        .get("question")
                        .map(value_to_display_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let options = obj
                        .get("options")
                        .and_then(|v| v.as_array())
                        .cloned()
                        .unwrap_or_default();
                    let multi = obj
                        .get("is_multi_select")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    if q_text.is_empty() && options.is_empty() {
                        continue;
                    }
                    let prefix = if total > 1 {
                        format!("**Q{}:** ", idx + 1)
                    } else {
                        "**Question:** ".to_string()
                    };
                    let tag = if multi { " _(multi-select)_" } else { "" };
                    let mut lines = vec![format!("{prefix}{q_text}{tag}")];
                    for (opt_idx, opt) in options.iter().enumerate() {
                        let letter = if opt_idx < 26 {
                            ((b'A' + opt_idx as u8) as char).to_string()
                        } else {
                            (opt_idx + 1).to_string()
                        };
                        let opt_text = value_to_display_str(opt).trim().to_string();
                        if !opt_text.is_empty() {
                            lines.push(format!("- **{letter}.** {opt_text}"));
                        }
                    }
                    blocks.push(lines.join("\n"));
                }
            }
        }
    }

    if blocks.is_empty() {
        let single_raw = args
            .get("question")
            .or_else(|| args.get("prompt"))
            .or_else(|| args.get("message"));
        if let Some(val) = single_raw {
            let decoded = decode_arg_value(val);
            let q_text = value_to_display_str(&decoded).trim().to_string();
            if !q_text.is_empty() {
                let mut lines = vec![format!("**Question:** {q_text}")];
                if let Some(opts_raw) = args.get("options") {
                    let opts_dec = decode_arg_value(opts_raw);
                    if let Some(arr) = opts_dec.as_array() {
                        for (opt_idx, opt) in arr.iter().enumerate() {
                            let letter = if opt_idx < 26 {
                                ((b'A' + opt_idx as u8) as char).to_string()
                            } else {
                                (opt_idx + 1).to_string()
                            };
                            let opt_text = value_to_display_str(opt).trim().to_string();
                            if !opt_text.is_empty() {
                                lines.push(format!("- **{letter}.** {opt_text}"));
                            }
                        }
                    }
                }
                blocks.push(lines.join("\n"));
            }
        }
    }

    blocks.join("\n\n").trim().to_string()
}

/// Extract the most recent question or assistant message from transcript steps.
/// Returns `(text, source_kind)` where `source_kind` is `"ask_question"`, `"assistant_message"`, or `"none"`.
pub fn extract_active_question_from_steps(steps: &[Value]) -> (String, &'static str) {
    for step in steps.iter().rev() {
        if step.get("type").and_then(|v| v.as_str()) != Some("PLANNER_RESPONSE") {
            continue;
        }
        if let Some(calls) = step.get("tool_calls").and_then(|v| v.as_array()) {
            for call in calls.iter().rev() {
                let Some(obj) = call.as_object() else {
                    continue;
                };
                let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if is_ask_tool_name(name) {
                    let formatted =
                        format_ask_question_payload(obj.get("args").and_then(|v| v.as_object()));
                    if !formatted.is_empty() {
                        return (formatted, "ask_question");
                    }
                }
            }
        }
        let content = step
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !content.is_empty() {
            return (content.to_string(), "assistant_message");
        }
    }
    (String::new(), "none")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let cut: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

fn summarize_tool_call(
    name: &str,
    args: &Map<String, Value>,
    result_hint: &str,
) -> (String, Vec<String>) {
    let mut touched_files = Vec::new();
    let mut detail = String::new();

    for key in FILE_ARG_KEYS {
        if let Some(raw_val) = args.get(*key) {
            let val = decode_arg_value(raw_val);
            if let Some(s) = val.as_str() {
                let fp = s.trim();
                if !fp.is_empty() {
                    touched_files.push(fp.to_string());
                    let start = args
                        .get("StartLine")
                        .map(decode_arg_value)
                        .map(|v| value_to_display_str(&v))
                        .unwrap_or_default();
                    let end = args
                        .get("EndLine")
                        .map(decode_arg_value)
                        .map(|v| value_to_display_str(&v))
                        .unwrap_or_default();
                    if !start.is_empty() && !end.is_empty() {
                        detail = format!("`{fp}` (L{start}-L{end})");
                    } else {
                        detail = format!("`{fp}`");
                    }
                    break;
                }
            }
        }
    }

    if detail.is_empty() {
        for key in CMD_ARG_KEYS {
            if let Some(raw_val) = args.get(*key) {
                let val = decode_arg_value(raw_val);
                if let Some(s) = val.as_str() {
                    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        detail = format!("`{}`", truncate_chars(&clean, 100));
                        break;
                    }
                }
            }
        }
    }

    if detail.is_empty() {
        for key in QUERY_ARG_KEYS {
            if let Some(raw_val) = args.get(*key) {
                let val = decode_arg_value(raw_val);
                if let Some(s) = val.as_str() {
                    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !clean.is_empty() {
                        detail = format!("`{}`", truncate_chars(&clean, 90));
                        break;
                    }
                }
            }
        }
    }

    if detail.is_empty() && !args.is_empty() {
        let keys_preview: String = args
            .keys()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        detail = format!("({keys_preview})");
    }

    let suffix = if result_hint.is_empty() {
        String::new()
    } else {
        format!(" -> {result_hint}")
    };
    let line = if detail.is_empty() {
        format!("- `{name}`{suffix}")
    } else {
        format!("- `{name}`: {detail}{suffix}")
    };
    (line, touched_files)
}

fn extract_result_hint(step: &Value) -> String {
    let content = step.get("content").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(caps) = exit_code_re().captures(content) {
        return format!("exit {}", &caps[1]);
    }
    let status = step
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    if !status.is_empty() && status != "DONE" {
        return status.to_ascii_lowercase();
    }
    String::new()
}

/// Extract the 3-5 most recent non-ask tool calls and touched file paths.
pub fn extract_recent_trail(steps: &[Value], limit: usize) -> (Vec<String>, Vec<String>) {
    let mut trail_entries = Vec::new();
    let mut touched_files = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();

    let total = steps.len();
    for idx in (0..total).rev() {
        let step = &steps[idx];
        if step.get("type").and_then(|v| v.as_str()) != Some("PLANNER_RESPONSE") {
            continue;
        }
        let Some(calls) = step.get("tool_calls").and_then(|v| v.as_array()) else {
            continue;
        };
        if calls.is_empty() {
            continue;
        }

        let mut generic_results = Vec::new();
        let mut j = idx + 1;
        while j < total && steps[j].get("type").and_then(|v| v.as_str()) == Some("GENERIC") {
            generic_results.push(&steps[j]);
            j += 1;
        }

        for c_idx in (0..calls.len()).rev() {
            let Some(call_obj) = calls[c_idx].as_object() else {
                continue;
            };
            let name = call_obj
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if name.is_empty() || is_ask_tool_name(name) {
                continue;
            }
            let empty_map = Map::new();
            let args = call_obj
                .get("args")
                .and_then(|v| v.as_object())
                .unwrap_or(&empty_map);
            let hint = if c_idx < generic_results.len() {
                extract_result_hint(generic_results[c_idx])
            } else {
                String::new()
            };
            let (line, files) = summarize_tool_call(name, args, &hint);
            trail_entries.push(line);
            for fpath in files {
                if seen_files.insert(fpath.clone()) {
                    touched_files.push(fpath);
                }
            }
            if trail_entries.len() >= limit {
                break;
            }
        }
        if trail_entries.len() >= limit {
            break;
        }
    }

    trail_entries.reverse();
    (trail_entries, touched_files)
}

/// Return a concise preview of the most recent user input in the transcript.
pub fn extract_last_user_request(steps: &[Value]) -> String {
    for step in steps.iter().rev() {
        if step.get("type").and_then(|v| v.as_str()) == Some("USER_INPUT") {
            let raw = step.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let inner = user_req_re()
                .captures(raw)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str())
                .unwrap_or(raw);
            let clean: String = inner.split_whitespace().collect::<Vec<_>>().join(" ");
            if !clean.is_empty() {
                return truncate_chars(&clean, 223);
            }
        }
    }
    String::new()
}

fn read_head_and_tail(path: &Path, head_bytes: u64, tail_bytes: u64) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let Ok(meta) = file.metadata() else {
        return String::new();
    };
    let size = meta.len();
    if size <= head_bytes + tail_bytes {
        let mut buf = Vec::with_capacity(size as usize);
        if file.read_to_end(&mut buf).is_err() {
            return String::new();
        }
        return String::from_utf8_lossy(&buf).into_owned();
    }
    let mut head = vec![0u8; head_bytes as usize];
    let n_head = file.read(&mut head).unwrap_or(0);
    head.truncate(n_head);

    let mut tail = vec![0u8; tail_bytes as usize];
    let n_tail = if file.seek(SeekFrom::Start(size.saturating_sub(tail_bytes))).is_ok() {
        file.read(&mut tail).unwrap_or(0)
    } else {
        0
    };
    tail.truncate(n_tail);

    let mut combined = Vec::with_capacity(head.len() + 1 + tail.len());
    combined.extend_from_slice(&head);
    combined.push(b'\n');
    combined.extend_from_slice(&tail);
    String::from_utf8_lossy(&combined).into_owned()
}

/// Find the most recent non-subagent Antigravity `transcript.jsonl`.
///
/// When `workspace` is `Some`, strictly matches transcripts containing that workspace path
/// (including Windows JSON-escaped and forward-slashed forms) and returns `None` unless
/// `allow_fallback` is `true`.
pub fn discover_latest_transcript(
    workspace: Option<&Path>,
    scan_limit: usize,
    allow_fallback: bool,
) -> Option<PathBuf> {
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for brain_dir in get_antigravity_brain_dirs() {
        let Ok(entries) = std::fs::read_dir(&brain_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let tr = p
                .join(".system_generated")
                .join("logs")
                .join("transcript.jsonl");
            if let Ok(meta) = tr.metadata() {
                if meta.is_file() {
                    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    candidates.push((mtime, tr));
                }
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut ws_needles: Vec<String> = Vec::new();
    if let Some(ws) = workspace {
        let mut raw_paths = vec![ws.to_string_lossy().into_owned()];
        if let Ok(resolved) = std::fs::canonicalize(ws) {
            let res_str = resolved.to_string_lossy().into_owned();
            if let Some(stripped) = res_str.strip_prefix(r"\\?\") {
                raw_paths.push(stripped.to_string());
            }
            raw_paths.push(res_str);
        }
        for base in raw_paths {
            for variant in [
                base.clone(),
                base.replace('\\', "\\\\"),
                base.replace('\\', "/"),
            ] {
                if !variant.is_empty() && !ws_needles.contains(&variant) {
                    ws_needles.push(variant);
                }
            }
        }
    }

    let mut fallback: Option<PathBuf> = None;
    for (_, tr_path) in candidates.into_iter().take(scan_limit) {
        if is_subagent_transcript(Some(&tr_path)) {
            continue;
        }
        if fallback.is_none() {
            fallback = Some(tr_path.clone());
        }
        if ws_needles.is_empty() {
            return Some(tr_path);
        }
        let sample = read_head_and_tail(&tr_path, 16384, 32768);
        if ws_needles.iter().any(|n| sample.contains(n.as_str())) {
            return Some(tr_path);
        }
    }

    if allow_fallback {
        fallback
    } else {
        None
    }
}
