//! Phase 1 orchestrator: builds the 4-block `<2,500`-word `ag_capsule.md` atomically.

use crate::capsule::arch_graph::extract_architecture_context;
use crate::capsule::code_context::build_targeted_code_context;
use crate::capsule::transcript::{
    extract_active_question_from_steps, extract_last_user_request, extract_recent_trail,
    read_tail_steps,
};
use crate::config::HARD_MAX_WORDS;
use crate::platform::paths::{get_capsule_path, get_meta_path, get_workspace_capsule_path};
use crate::redact::redact_text;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tempfile::NamedTempFile;

#[derive(Debug, Clone)]
pub struct CapsuleInput {
    pub workspace: PathBuf,
    pub event: String,
    pub question_text: String,
    pub transcript_path: Option<PathBuf>,
    pub conversation_id: String,
    pub model_name: String,
    pub last_user_input: String,
    pub extra_files: Vec<String>,
}

impl CapsuleInput {
    pub fn new(workspace: PathBuf, event: impl Into<String>) -> Self {
        Self {
            workspace,
            event: event.into(),
            question_text: String::new(),
            transcript_path: None,
            conversation_id: String::new(),
            model_name: String::new(),
            last_user_input: String::new(),
            extra_files: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapsuleMeta {
    pub timestamp: String,
    pub event: String,
    pub workspace: String,
    pub workspace_name: String,
    pub conversation_id: String,
    pub model_name: String,
    pub word_count: usize,
    pub max_words: usize,
    pub redaction_count: usize,
    pub targeted_files: Vec<String>,
    pub arch_source: String,
    pub build_ms: f64,
    pub question_preview: String,
}

#[derive(Debug, Clone)]
pub struct CapsuleResult {
    pub capsule_path: PathBuf,
    pub meta_path: PathBuf,
    pub word_count: usize,
    pub redaction_count: usize,
    pub targeted_files: Vec<String>,
    pub arch_source: String,
    pub build_ms: f64,
    pub content: String,
}

/// Return whitespace-delimited word count.
pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

fn trim_to_words(text: &str, limit: usize, suffix: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= limit {
        return text.to_string();
    }
    let suffix_words = suffix.split_whitespace().count();
    let keep = limit.saturating_sub(suffix_words).max(1);
    format!("{}{}", words[..keep].join(" "), suffix)
}

fn trim_lines_to_words(text: &str, limit: usize) -> String {
    if count_words(text) <= limit {
        return text.to_string();
    }
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0usize;
    let soft_limit = limit.saturating_sub(8).max(1);
    for ln in text.lines() {
        let w = ln.split_whitespace().count();
        if used + w > soft_limit {
            break;
        }
        kept.push(ln);
        used += w;
    }
    if kept.is_empty() {
        return trim_to_words(text, limit, "\n\n_(trimmed to fit word budget)_");
    }
    let fence_count = kept
        .iter()
        .filter(|ln| ln.trim_start().starts_with("```"))
        .count();
    let mut out: Vec<String> = kept.into_iter().map(str::to_string).collect();
    if fence_count % 2 == 1 {
        out.push("```".to_string());
    }
    out.push("_(trimmed to fit word budget)_".to_string());
    out.join("\n")
}

fn assemble(header: &str, b1: &str, b2: &str, b3: &str, b4: &str) -> String {
    format!(
        "{header}\n\n## 1. Active Question & Options\n\n{b1}\n\n## 2. Recent Agent Trail\n\n{b2}\n\n## 3. Targeted Code Context\n\n{b3}\n\n## 4. Architecture Graph Hook\n\n{b4}\n"
    )
}

/// Assemble the 4 blocks and guarantee total word count stays strictly below 2,500.
pub fn enforce_word_budget(
    header: &str,
    b1: &str,
    b2: &str,
    b3: &str,
    b4: &str,
    max_words: usize,
) -> String {
    let ceiling = max_words.clamp(400, HARD_MAX_WORDS);
    let mut b1_s = b1.to_string();
    let mut b2_s = b2.to_string();
    let mut b3_s = b3.to_string();
    let mut b4_s = b4.to_string();

    let mut assembled = assemble(header, &b1_s, &b2_s, &b3_s, &b4_s);
    if count_words(&assembled) <= ceiling {
        return assembled;
    }

    if count_words(&b4_s) > 220 {
        b4_s = trim_lines_to_words(&b4_s, 220);
        assembled = assemble(header, &b1_s, &b2_s, &b3_s, &b4_s);
        if count_words(&assembled) <= ceiling {
            return assembled;
        }
    }

    let overhead3 = count_words(&assemble(header, &b1_s, &b2_s, "", &b4_s));
    let b3_budget = ceiling.saturating_sub(overhead3).max(250);
    if count_words(&b3_s) > b3_budget {
        b3_s = trim_lines_to_words(&b3_s, b3_budget);
        assembled = assemble(header, &b1_s, &b2_s, &b3_s, &b4_s);
        if count_words(&assembled) <= ceiling {
            return assembled;
        }
    }

    if count_words(&b2_s) > 220 {
        b2_s = trim_lines_to_words(&b2_s, 220);
        assembled = assemble(header, &b1_s, &b2_s, &b3_s, &b4_s);
        if count_words(&assembled) <= ceiling {
            return assembled;
        }
    }

    let overhead1 = count_words(&assemble(header, "", &b2_s, &b3_s, &b4_s));
    let b1_budget = ceiling.saturating_sub(overhead1).max(200);
    if count_words(&b1_s) > b1_budget {
        b1_s = trim_to_words(&b1_s, b1_budget, "\n\n_(trimmed to fit word budget)_");
        assembled = assemble(header, &b1_s, &b2_s, &b3_s, &b4_s);
    }

    if count_words(&assembled) > ceiling {
        assembled = trim_to_words(&assembled, ceiling, "\n\n_(trimmed to fit word budget)_");
    }
    assembled
}

/// Atomically write UTF-8 text via sibling temp file + rename.
pub fn atomic_write_text(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let parent_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut tmp = NamedTempFile::new_in(parent_dir)?;
    tmp.write_all(content.as_bytes())?;
    tmp.flush()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Build and atomically write the 4-block local context capsule (0 tokens).
pub fn build_capsule(
    inp: CapsuleInput,
    capsule_path_override: Option<&Path>,
    max_words: usize,
) -> std::io::Result<CapsuleResult> {
    let started = Instant::now();
    let target_path = capsule_path_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| get_capsule_path(None, None));
    let workspace = if inp.workspace.exists() {
        std::fs::canonicalize(&inp.workspace).unwrap_or(inp.workspace)
    } else {
        inp.workspace
    };

    let steps = inp
        .transcript_path
        .as_deref()
        .map(|p| read_tail_steps(Some(p), 131072))
        .unwrap_or_default();

    let mut question_text = inp.question_text.trim().to_string();
    if question_text.is_empty() && !steps.is_empty() {
        let (q, _) = extract_active_question_from_steps(&steps);
        question_text = q;
    }
    if question_text.is_empty() {
        question_text = "_No active question captured yet._".to_string();
    }

    let (trail_lines, trail_files) = if !steps.is_empty() {
        extract_recent_trail(&steps, 5)
    } else {
        (Vec::new(), Vec::new())
    };
    let last_user = if !inp.last_user_input.trim().is_empty() {
        inp.last_user_input.trim().to_string()
    } else if !steps.is_empty() {
        extract_last_user_request(&steps)
    } else {
        String::new()
    };

    let mut b2_parts = Vec::new();
    if !last_user.is_empty() {
        b2_parts.push(format!("**Current User Goal:** {last_user}"));
    }
    if !trail_lines.is_empty() {
        b2_parts.push(trail_lines.join("\n"));
    } else {
        b2_parts.push("_No recent tool actions found in transcript._".to_string());
    }
    let block2_raw = b2_parts.join("\n\n");

    let (block3_raw, targeted_files) = build_targeted_code_context(
        &workspace,
        &question_text,
        &trail_files,
        &inp.extra_files,
        8,
    );
    let (block4_raw, arch_source) =
        extract_architecture_context(&workspace, &targeted_files, &question_text, 20);

    let now_iso = Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let ws_name = workspace
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace")
        .to_string();
    let mut header_lines = vec![
        "# Antigravity Context Capsule".to_string(),
        format!("- **Updated:** `{now_iso}` | **Trigger:** `{}`", inp.event),
        format!("- **Workspace:** `{ws_name}` (`{}`)", workspace.display()),
    ];
    if !inp.conversation_id.is_empty() || !inp.model_name.is_empty() {
        let mut bits = Vec::new();
        if !inp.conversation_id.is_empty() {
            bits.push(format!("**Conversation:** `{}`", inp.conversation_id));
        }
        if !inp.model_name.is_empty() {
            bits.push(format!("**Agent Model:** `{}`", inp.model_name));
        }
        header_lines.push(format!("- {}", bits.join(" | ")));
    }
    let header_raw = header_lines.join("\n");

    // Redact all blocks BEFORE assembling & writing to disk
    let mut redaction_total = 0usize;
    let (header, n) = redact_text(&header_raw);
    redaction_total += n;
    let (block1, n) = redact_text(&question_text);
    redaction_total += n;
    let (block2, n) = redact_text(&block2_raw);
    redaction_total += n;
    let (block3, n) = redact_text(&block3_raw);
    redaction_total += n;
    let (block4, n) = redact_text(&block4_raw);
    redaction_total += n;

    let final_md = enforce_word_budget(&header, &block1, &block2, &block3, &block4, max_words);
    let word_count = count_words(&final_md);

    let env_override = env::var("AG_SIDEKICK_CAPSULE")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    let explicit_override = capsule_path_override.is_some() || env_override;

    let (primary_path, secondary_path) = if explicit_override {
        (target_path, None)
    } else {
        let ws_cap = get_workspace_capsule_path(&workspace);
        let sec = if target_path != ws_cap {
            Some(target_path)
        } else {
            None
        };
        (ws_cap, sec)
    };

    let primary_meta = get_meta_path(&primary_path);
    atomic_write_text(&primary_path, &final_md)?;
    if let Some(ref sec) = secondary_path {
        atomic_write_text(sec, &final_md)?;
    }

    let build_ms = (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
    let mut preview: String = block1
        .lines()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    if preview.chars().count() > 160 {
        let cut: String = preview.chars().take(157).collect();
        preview = format!("{}...", cut.trim_end());
    }

    let meta = CapsuleMeta {
        timestamp: now_iso,
        event: inp.event,
        workspace: workspace.to_string_lossy().into_owned(),
        workspace_name: ws_name,
        conversation_id: inp.conversation_id,
        model_name: inp.model_name,
        word_count,
        max_words: max_words.min(HARD_MAX_WORDS),
        redaction_count: redaction_total,
        targeted_files: targeted_files.clone(),
        arch_source: arch_source.clone(),
        build_ms,
        question_preview: preview,
    };
    let meta_json = format!(
        "{}\n",
        serde_json::to_string_pretty(&meta).unwrap_or_else(|_| "{}".to_string())
    );
    atomic_write_text(&primary_meta, &meta_json)?;
    if let Some(ref sec) = secondary_path {
        atomic_write_text(&get_meta_path(sec), &meta_json)?;
    }

    Ok(CapsuleResult {
        capsule_path: primary_path,
        meta_path: primary_meta,
        word_count,
        redaction_count: redaction_total,
        targeted_files,
        arch_source,
        build_ms,
        content: final_md,
    })
}
