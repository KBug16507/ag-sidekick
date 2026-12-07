//! Antigravity lifecycle hook handler (`PreToolUse`: `ask_question` & `Stop`).
//!
//! Strictly follows Antigravity's `hooks.json` stdin/stdout JSON contract:
//! - Never prints logs or debug output to stdout.
//! - Fails open on any unexpected error so Antigravity is never blocked.
//! - Runs in <5ms as a native Pure-Rust binary.

use crate::capsule::builder::{build_capsule, CapsuleInput};
use crate::capsule::transcript::{
    extract_active_question_from_steps, format_ask_question_payload, is_subagent_transcript,
    read_tail_steps,
};
use serde_json::{json, Value};
use std::env;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

fn resolve_workspace(payload: &Value) -> PathBuf {
    if let Some(cwd) = payload.get("cwd").and_then(|v| v.as_str()) {
        let trimmed = cwd.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.exists() {
                return p;
            }
        }
    }
    if let Some(arr) = payload.get("workspacePaths").and_then(|v| v.as_array()) {
        for raw in arr {
            if let Some(s) = raw.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    let p = PathBuf::from(trimmed);
                    if p.exists() {
                        return p;
                    }
                }
            }
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn resolve_transcript(payload: &Value) -> Option<PathBuf> {
    let raw = payload.get("transcriptPath").and_then(|v| v.as_str())?.trim();
    if raw.is_empty() {
        return None;
    }
    let p = PathBuf::from(raw);
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

/// Process one Antigravity hook JSON payload and return the stdout response JSON value.
pub fn handle_hook_payload(payload: &Value, capsule_override: Option<&Path>) -> Value {
    let event = payload
        .get("hookEventName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();

    // Loop guard: never let ag-sidekick's own internal `agy` worker overwrite the user's capsule.
    if env::var("AG_SIDEKICK_INTERNAL").as_deref() == Ok("1") {
        return match event {
            "PreToolUse" => json!({"decision": "allow"}),
            "Stop" => json!({"decision": "stop"}),
            _ => json!({}),
        };
    }

    let workspace = resolve_workspace(payload);
    let transcript_path = resolve_transcript(payload);
    let conv_id = payload
        .get("conversationId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let model_name = payload
        .get("modelName")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let last_user = payload
        .get("lastUserInput")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if event == "PreToolUse" {
        let tool_call = payload.get("toolCall").and_then(|v| v.as_object());
        let tool_name = tool_call
            .and_then(|tc| tc.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("ask_question");
        let args = tool_call.and_then(|tc| tc.get("args")).and_then(|v| v.as_object());
        let question_text = format_ask_question_payload(args);

        let mut inp = CapsuleInput::new(workspace, format!("PreToolUse:{tool_name}"));
        inp.question_text = question_text;
        inp.transcript_path = transcript_path;
        inp.conversation_id = conv_id;
        inp.model_name = model_name;
        inp.last_user_input = last_user;

        let _ = build_capsule(inp, capsule_override, 2400);
        return json!({"decision": "allow"});
    }

    if event == "Stop" {
        let reason = payload
            .get("terminationReason")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if reason == "USER_CANCELED" {
            return json!({"decision": "stop"});
        }
        if payload.get("fullyIdle").and_then(|v| v.as_bool()) == Some(false) {
            return json!({"decision": "stop"});
        }
        if is_subagent_transcript(transcript_path.as_deref()) {
            return json!({"decision": "stop"});
        }

        let mut question_text = String::new();
        if reason == "ERROR" {
            let err_msg = payload
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if !err_msg.is_empty() {
                question_text = format!("**Agent stopped with error:**\n\n{err_msg}");
            }
        }

        if question_text.is_empty() {
            if let Some(ref tr) = transcript_path {
                let steps = read_tail_steps(Some(tr.as_path()), 131072);
                let (q, _) = extract_active_question_from_steps(&steps);
                question_text = q;
            }
        }

        if !question_text.is_empty() {
            let suffix = if reason.is_empty() {
                "NO_TOOL_CALL"
            } else {
                reason
            };
            let mut inp = CapsuleInput::new(workspace, format!("Stop:{suffix}"));
            inp.question_text = question_text;
            inp.transcript_path = transcript_path;
            inp.conversation_id = conv_id;
            inp.model_name = model_name;
            inp.last_user_input = last_user;
            let _ = build_capsule(inp, capsule_override, 2400);
        }
        return json!({"decision": "stop"});
    }

    json!({})
}

/// Read Antigravity hook JSON from stdin, build capsule, and emit JSON on stdout (fail-open).
pub fn run_hook_stdio() -> i32 {
    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);
    let payload: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
    };

    let response = std::panic::catch_unwind(|| handle_hook_payload(&payload, None)).unwrap_or_else(
        |_| {
            let ev = payload
                .get("hookEventName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            match ev {
                "PreToolUse" => json!({"decision": "allow"}),
                "Stop" => json!({"decision": "stop"}),
                _ => json!({}),
            }
        },
    );

    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{response}");
    let _ = stdout.flush();
    0
}
