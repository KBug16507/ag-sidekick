//! Pure-Rust streaming HTTP client (`ureq` + `rustls`) for Gemini REST and OpenAI-compatible APIs.

use crate::config::{resolve_provider_and_model, SidekickConfig};
use crate::prompts::ChatTurn;
use crate::redact::redact_text;
use serde_json::{json, Value};
use std::fmt;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub struct LlmError(pub String);

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LlmError {}

/// Return `true` only if `base_url` parses with a strictly local hostname.
pub fn is_local_endpoint(base_url: &str) -> bool {
    let Ok(parsed) = Url::parse(base_url.trim()) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "0.0.0.0" | "::1" | "[::1]"
    )
}

/// Check whether the resolved provider can make requests.
pub fn has_llm_credentials(cfg: &SidekickConfig) -> (bool, String) {
    let (provider, model, base_url) = resolve_provider_and_model(cfg);
    if provider == "agy" {
        return (which::which("agy").is_ok(), format!("agy:{model}"));
    }
    if !cfg.api_key.is_empty() {
        return (true, format!("{provider}:{model}"));
    }
    if provider == "openai" && is_local_endpoint(&base_url) {
        return (true, format!("openai-local:{model}"));
    }
    (false, format!("{provider}:{model}"))
}

pub fn normalize_gemini_model_id(model: &str) -> &str {
    model.strip_prefix("models/").unwrap_or(model)
}

#[allow(clippy::too_many_arguments)]
fn stream_gemini<F>(
    messages: &[ChatTurn],
    system_prompt: &str,
    model: &str,
    base_url: &str,
    api_key: &str,
    timeout_secs: f64,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<(), LlmError>
where
    F: FnMut(&str),
{
    let model_id = normalize_gemini_model_id(model);
    let url = format!("{base_url}/models/{model_id}:streamGenerateContent?alt=sse");

    let contents: Vec<Value> = messages
        .iter()
        .map(|m| {
            let role = if m.role == "assistant" {
                "model"
            } else {
                "user"
            };
            json!({
                "role": role,
                "parts": [{"text": m.content}]
            })
        })
        .collect();

    let payload = json!({
        "systemInstruction": {"parts": [{"text": system_prompt}]},
        "contents": contents,
        "generationConfig": {"temperature": 0.3}
    });

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs_f64(timeout_secs.max(5.0)))
        .build();

    let resp = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream")
        .set("x-goog-api-key", api_key)
        .send_json(payload)
        .map_err(|err| map_ureq_error("Gemini API", err))?;

    let reader = BufReader::new(resp.into_reader());
    for line_res in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line = line_res.map_err(|e| LlmError(format!("Gemini API stream error: {e}")))?;
        let trimmed = line.trim();
        let Some(data_str) = trimmed.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data_str.is_empty() || data_str == "[DONE]" {
            continue;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data_str) else {
            continue;
        };
        let Some(candidates) = chunk.get("candidates").and_then(|v| v.as_array()) else {
            continue;
        };
        if let Some(parts) = candidates
            .first()
            .and_then(|c| c.get("content"))
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.as_array())
        {
            for part in parts {
                if let Some(text) = part.get("text").and_then(|t| t.as_str()) {
                    if !text.is_empty() {
                        on_chunk(text);
                    }
                }
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn stream_openai<F>(
    messages: &[ChatTurn],
    system_prompt: &str,
    model: &str,
    base_url: &str,
    api_key: &str,
    timeout_secs: f64,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<(), LlmError>
where
    F: FnMut(&str),
{
    let url = if base_url.ends_with("/chat/completions") {
        base_url.to_string()
    } else {
        format!("{base_url}/chat/completions")
    };

    let mut wire_messages = Vec::with_capacity(messages.len() + 1);
    wire_messages.push(json!({"role": "system", "content": system_prompt}));
    for m in messages {
        wire_messages.push(json!({"role": m.role, "content": m.content}));
    }

    let payload = json!({
        "model": model,
        "messages": wire_messages,
        "stream": true,
        "temperature": 0.3
    });

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs_f64(timeout_secs.max(5.0)))
        .build();

    let mut req = agent
        .post(&url)
        .set("Content-Type", "application/json")
        .set("Accept", "text/event-stream");
    if !api_key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {api_key}"));
    }

    let resp = req
        .send_json(payload)
        .map_err(|err| map_ureq_error("OpenAI-compatible API", err))?;

    let reader = BufReader::new(resp.into_reader());
    for line_res in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let line =
            line_res.map_err(|e| LlmError(format!("OpenAI-compatible API stream error: {e}")))?;
        let trimmed = line.trim();
        let Some(data_str) = trimmed.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data_str == "[DONE]" {
            break;
        }
        if data_str.is_empty() {
            continue;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data_str) else {
            continue;
        };
        if let Some(text) = chunk
            .get("choices")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("content"))
            .and_then(|t| t.as_str())
        {
            if !text.is_empty() {
                on_chunk(text);
            }
        }
    }

    Ok(())
}

fn map_ureq_error(label: &str, err: ureq::Error) -> LlmError {
    match err {
        ureq::Error::Status(code, resp) => {
            let raw_body = resp.into_string().unwrap_or_default();
            let snippet: String = raw_body.chars().take(300).collect();
            let (safe_body, _) = redact_text(&snippet);
            LlmError(format!("{label} HTTP {code}: {safe_body}"))
        }
        ureq::Error::Transport(t) => LlmError(format!("{label} connection error: {t}")),
    }
}

/// Stream text chunks from the configured HTTP side-channel LLM endpoint (Gemini or OpenAI-compatible).
pub fn stream_chat<F>(
    messages: &[ChatTurn],
    system_prompt: &str,
    cfg: &SidekickConfig,
    cancel: &AtomicBool,
    on_chunk: F,
) -> Result<(), LlmError>
where
    F: FnMut(&str),
{
    let (provider, model, base_url) = resolve_provider_and_model(cfg);
    if provider == "agy" {
        return Err(LlmError(
            "Provider 'agy' uses AgyStreamSession rather than HTTP stream_chat().".to_string(),
        ));
    }

    let (ok, _) = has_llm_credentials(cfg);
    if !ok {
        return Err(LlmError(
            "Missing API key. Set GEMINI_API_KEY (or AG_SIDEKICK_API_KEY), or point AG_SIDEKICK_BASE_URL to a local OpenAI-compatible server (e.g. Ollama).".to_string(),
        ));
    }

    if provider == "openai" {
        stream_openai(
            messages,
            system_prompt,
            &model,
            &base_url,
            &cfg.api_key,
            cfg.timeout_seconds,
            cancel,
            on_chunk,
        )
    } else {
        stream_gemini(
            messages,
            system_prompt,
            &model,
            &base_url,
            &cfg.api_key,
            cfg.timeout_seconds,
            cancel,
            on_chunk,
        )
    }
}
