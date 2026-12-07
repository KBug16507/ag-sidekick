//! Targeted git summary and Pure-Rust multi-language structural signature extractor.
//!
//! Never dumps full long files; extracts only class/function/interface/type signatures.

use crate::platform::paths::normalize_rel_path;
use crate::redact::is_sensitive_path;
use regex::Regex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use walkdir::WalkDir;

pub const MAX_FILE_BYTES: u64 = 256 * 1024;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "build",
    "target",
    ".next",
    ".cache",
    "graphify-out",
    ".mypy_cache",
    ".pytest_cache",
];

struct SigPatterns {
    mentioned_file: Regex,
    py_def: Regex,
    py_class: Regex,
    py_ann_assign: Regex,
    py_type_alias: Regex,
    ts: Regex,
    go: Regex,
    rust: Regex,
    generic: Regex,
    config_heading: Regex,
}

fn sig_patterns() -> &'static SigPatterns {
    static PATS: OnceLock<SigPatterns> = OnceLock::new();
    PATS.get_or_init(|| SigPatterns {
        mentioned_file: Regex::new(
            r"(?:^|[^A-Za-z0-9_])([A-Za-z0-9_./\\-]+\.(?:py|pyi|ts|tsx|js|jsx|mjs|mts|go|rs|java|kt|cs|c|cc|cpp|h|hpp|rb|php|sh|sql|yaml|yml|toml|json|md))(?:[^A-Za-z0-9_]|$)"
        ).unwrap(),
        py_def: Regex::new(r"^(\s*)(async\s+def|def)\s+([A-Za-z_]\w*)\s*\(").unwrap(),
        py_class: Regex::new(r"^(\s*)class\s+([A-Za-z_]\w*)").unwrap(),
        py_ann_assign: Regex::new(r"^(\s*)([A-Za-z_]\w*)\s*:\s*([^=\n]+)").unwrap(),
        py_type_alias: Regex::new(r"^type\s+[A-Za-z_]\w*\s*=").unwrap(),
        ts: Regex::new(
            r"^\s*(?:export\s+(?:default\s+)?)?(?:declare\s+)?(?:abstract\s+)?(?:(?:async\s+)?function\b|class\b|interface\b|type\b|enum\b|const\s+[A-Za-z_$][\w$]*\s*=\s*(?:async\s*)?\([^)]*\)\s*(?::[^=]+)?=>|(?:public|private|protected|readonly|static)\s+(?:async\s+)?[A-Za-z_$][\w$]*\s*\()"
        ).unwrap(),
        go: Regex::new(r"^\s*(?:package\s+\w+|type\s+[A-Za-z_]\w*\s+(?:struct|interface)\b|func\s+)").unwrap(),
        rust: Regex::new(
            r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:fn\b|struct\b|enum\b|trait\b|impl\b|type\b|mod\b)"
        ).unwrap(),
        generic: Regex::new(
            r"^\s*(?:public|private|protected|internal|static|final|abstract|virtual|override|async|def|func|fn|class|struct|interface|enum|trait|CREATE\s+TABLE|CREATE\s+INDEX)\b"
        ).unwrap(),
        config_heading: Regex::new(r"^\s*(?:#{1,3}\s+\S|\[[^\]]+\]|[A-Za-z_][\w.-]*:\s*$)").unwrap(),
    })
}

/// Run `git status -s` and `git diff --stat`.
/// Preserves leading spaces on line 1 (e.g. ` M src/app.py`) so filenames are never truncated.
pub fn get_git_summary(workspace: &Path) -> (String, String, Vec<String>) {
    if !workspace.is_dir() {
        return (String::new(), String::new(), Vec::new());
    }

    let run_git = |args: &[&str]| -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(workspace)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output();
        match output {
            Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
                .trim_end_matches(['\r', '\n'])
                .to_string(),
            _ => String::new(),
        }
    };

    let status_out = run_git(&["status", "-s"]);
    let diff_stat = run_git(&["diff", "--stat"]);

    let mut modified = Vec::new();
    for line in status_out.lines() {
        if line.len() < 4 {
            continue;
        }
        let mut raw_path = line[3..].trim();
        if let Some((_, dest)) = raw_path.split_once(" -> ") {
            raw_path = dest.trim();
        }
        raw_path = raw_path.trim_matches('"');
        if !raw_path.is_empty() {
            modified.push(normalize_rel_path(raw_path));
        }
    }

    (status_out, diff_stat, modified)
}

fn bounded_find_filename(workspace: &Path, filename: &str, max_depth: usize) -> Option<PathBuf> {
    let walker = WalkDir::new(workspace)
        .max_depth(max_depth + 1)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                if IGNORED_DIRS.contains(&name.as_ref()) || name.starts_with('.') {
                    return false;
                }
            }
            true
        });

    for entry in walker.flatten() {
        if (entry.file_type().is_file() || entry.file_type().is_symlink())
            && entry.file_name().to_string_lossy() == filename
        {
            return Some(entry.into_path());
        }
    }
    None
}

/// Extract existing workspace file paths referenced in question/options text.
/// Blocks symlink escapes outside `workspace`.
pub fn extract_mentioned_files(text: &str, workspace: &Path) -> Vec<PathBuf> {
    if text.is_empty() || !workspace.is_dir() {
        return Vec::new();
    }
    let ws_resolved = std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut found = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    for caps in sig_patterns().mentioned_file.captures_iter(text) {
        let Some(m) = caps.get(1) else {
            continue;
        };
        let token = normalize_rel_path(m.as_str());
        if token.is_empty() {
            continue;
        }

        let direct = ws_resolved.join(&token);
        if let Ok(resolved) = std::fs::canonicalize(&direct) {
            if resolved.is_file() && resolved.starts_with(&ws_resolved) && seen.insert(resolved.clone()) {
                found.push(resolved);
                continue;
            }
        }

        if !token.contains('/') {
            if let Some(located) = bounded_find_filename(&ws_resolved, &token, 4) {
                if let Ok(resolved) = std::fs::canonicalize(&located) {
                    if resolved.is_file()
                        && resolved.starts_with(&ws_resolved)
                        && seen.insert(resolved.clone())
                    {
                        found.push(resolved);
                    }
                }
            }
        }
    }

    found
}

fn truncate_line(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let cut: String = s.chars().take(max_chars.saturating_sub(3)).collect();
    format!("{}...", cut.trim_end())
}

fn extract_next_docstring(lines: &[&str], start_idx: usize, parent_indent: usize) -> Option<String> {
    for &ln in lines.iter().skip(start_idx).take(3) {
        let trimmed = ln.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = ln.len() - ln.trim_start().len();
        if indent <= parent_indent {
            return None;
        }
        for delim in ["\"\"\"", "'''"] {
            if let Some(rest) = trimmed.strip_prefix(delim) {
                let first = rest.split(delim).next().unwrap_or("").trim();
                if !first.is_empty() {
                    return Some(truncate_line(first, 72));
                }
                return None;
            }
        }
        return None;
    }
    None
}

fn extract_python_signatures(source: &str, max_signatures: usize) -> Vec<String> {
    let pats = sig_patterns();
    let lines: Vec<&str> = source.lines().collect();
    let mut sigs = Vec::new();
    let mut in_class_indent: Option<usize> = None;

    let mut i = 0;
    while i < lines.len() && sigs.len() < max_signatures {
        let line = lines[i];
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        if let Some(cls_indent) = in_class_indent {
            if indent <= cls_indent {
                in_class_indent = None;
            }
        }

        // Top-level or nested class
        if pats.py_class.is_match(line) && indent == 0 {
            let mut header = trimmed.to_string();
            let mut end_i = i;
            while !header.ends_with(':') && end_i + 1 < lines.len() && end_i - i < 4 {
                end_i += 1;
                header.push(' ');
                header.push_str(lines[end_i].trim());
            }
            let doc_suffix = extract_next_docstring(&lines, end_i + 1, indent)
                .map(|d| format!("  # {d}"))
                .unwrap_or_default();
            sigs.push(format!("L{}: {}{}", i + 1, truncate_line(&header, 140), doc_suffix));
            in_class_indent = Some(indent);
            i = end_i + 1;
            continue;
        }

        // Top-level function or class method (indent <= 4)
        if pats.py_def.is_match(line) && (indent == 0 || in_class_indent.is_some()) {
            let mut header = trimmed.to_string();
            let mut end_i = i;
            while !header.ends_with(':') && end_i + 1 < lines.len() && end_i - i < 8 {
                end_i += 1;
                header.push(' ');
                header.push_str(lines[end_i].trim());
            }
            // Strip inline body if single-line `def foo(): return 1`
            if let Some(colon_pos) = header.rfind(':') {
                let after = header[colon_pos + 1..].trim();
                if !after.is_empty() && !after.starts_with('#') {
                    header.truncate(colon_pos + 1);
                }
            }
            let prefix = if in_class_indent.is_some() && indent > 0 {
                "  "
            } else {
                ""
            };
            let doc_suffix = extract_next_docstring(&lines, end_i + 1, indent)
                .map(|d| format!("  # {d}"))
                .unwrap_or_default();
            sigs.push(format!(
                "L{}: {}{}{}",
                i + 1,
                prefix,
                truncate_line(&header, 140),
                doc_suffix
            ));
            i = end_i + 1;
            continue;
        }

        // Type alias (Python 3.12+)
        if indent == 0 && pats.py_type_alias.is_match(line) {
            sigs.push(format!("L{}: {}", i + 1, truncate_line(trimmed, 140)));
            i += 1;
            continue;
        }

        // Class field or top-level typed constant
        if let Some(caps) = pats.py_ann_assign.captures(line) {
            let name = &caps[2];
            let ann = caps[3].trim();
            if in_class_indent.is_some() && indent > 0 && indent <= 4 {
                sigs.push(format!("L{}:   {name}: {}", i + 1, truncate_line(ann, 100)));
            } else if indent == 0
                && (name.chars().all(|c| !c.is_ascii_lowercase())
                    || name.ends_with("Type")
                    || name.ends_with("Alias"))
            {
                sigs.push(format!("L{}: {name}: {}", i + 1, truncate_line(ann, 100)));
            }
        }

        i += 1;
    }

    sigs
}

fn extract_regex_signatures(source: &str, pattern: &Regex, max_signatures: usize) -> Vec<String> {
    let mut sigs = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        if pattern.is_match(line) {
            let cleaned = truncate_line(line.trim(), 140);
            sigs.push(format!("L{}: {cleaned}", idx + 1));
            if sigs.len() >= max_signatures {
                break;
            }
        }
    }
    sigs
}

/// Extract compact structural signatures from a source file without dumping its body.
pub fn extract_file_signatures(file_path: &Path, max_signatures: usize) -> Vec<String> {
    if is_sensitive_path(file_path) {
        return vec!["[SKIPPED: sensitive file]".to_string()];
    }
    if !file_path.is_file() {
        return Vec::new();
    }
    let Ok(meta) = file_path.metadata() else {
        return Vec::new();
    };
    let size = meta.len();
    if size == 0 {
        return vec!["(empty file)".to_string()];
    }
    if size > MAX_FILE_BYTES {
        return vec![format!("[SKIPPED: file exceeds {}KB]", MAX_FILE_BYTES / 1024)];
    }

    let Ok(raw_bytes) = std::fs::read(file_path) else {
        return Vec::new();
    };
    let probe_len = raw_bytes.len().min(1024);
    if raw_bytes[..probe_len].contains(&0) {
        return vec!["[SKIPPED: binary file]".to_string()];
    }

    let source = String::from_utf8_lossy(&raw_bytes);
    let ext = file_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let pats = sig_patterns();

    match ext.as_str() {
        "py" | "pyi" => extract_python_signatures(&source, max_signatures),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "mts" => {
            extract_regex_signatures(&source, &pats.ts, max_signatures)
        }
        "go" => extract_regex_signatures(&source, &pats.go, max_signatures),
        "rs" => extract_regex_signatures(&source, &pats.rust, max_signatures),
        "md" | "toml" | "yaml" | "yml" => {
            extract_regex_signatures(&source, &pats.config_heading, max_signatures.min(15))
        }
        _ => extract_regex_signatures(&source, &pats.generic, max_signatures),
    }
}

fn to_rel_path(file_path: &Path, ws_resolved: &Path) -> String {
    let resolved = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if let Ok(rel) = resolved.strip_prefix(ws_resolved) {
        return normalize_rel_path(&rel.to_string_lossy());
    }
    normalize_rel_path(&file_path.to_string_lossy())
}

/// Build Block 3 (git status/diff + targeted structural signatures).
/// Returns `(markdown_text, relative_targeted_file_list)`.
pub fn build_targeted_code_context(
    workspace: &Path,
    question_text: &str,
    trail_files: &[String],
    extra_files: &[String],
    max_files: usize,
) -> (String, Vec<String>) {
    let ws_resolved = if workspace.exists() {
        std::fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf())
    } else {
        workspace.to_path_buf()
    };
    let (status_out, diff_stat, git_modified) = get_git_summary(&ws_resolved);

    let mut ordered_paths: Vec<PathBuf> = Vec::new();
    let mut seen_keys: HashSet<String> = HashSet::new();

    let mut add_candidate = |raw: PathBuf| {
        if ordered_paths.len() >= max_files {
            return;
        }
        let p = if raw.is_absolute() {
            raw
        } else {
            ws_resolved.join(raw)
        };
        let resolved = std::fs::canonicalize(&p).unwrap_or(p);
        let key = normalize_rel_path(&resolved.to_string_lossy());
        if seen_keys.contains(&key) {
            return;
        }
        if !is_sensitive_path(&resolved) && !resolved.is_file() {
            return;
        }
        seen_keys.insert(key);
        ordered_paths.push(resolved);
    };

    for p in extract_mentioned_files(question_text, &ws_resolved) {
        add_candidate(p);
    }
    for raw in extra_files {
        add_candidate(PathBuf::from(raw));
    }
    for raw in trail_files {
        add_candidate(PathBuf::from(raw));
    }
    for rel in git_modified {
        add_candidate(PathBuf::from(rel));
    }

    let mut sections: Vec<String> = Vec::new();
    if !status_out.is_empty() {
        let status_lines: Vec<&str> = status_out.lines().take(25).collect();
        sections.push(format!(
            "### Git Status (`git status -s`)\n```text\n{}\n```",
            status_lines.join("\n")
        ));
    }
    if !diff_stat.is_empty() {
        let diff_lines: Vec<&str> = diff_stat.lines().take(20).collect();
        sections.push(format!(
            "### Git Diff Stat (`git diff --stat`)\n```text\n{}\n```",
            diff_lines.join("\n")
        ));
    }

    let mut rel_targeted = Vec::new();
    let mut sig_blocks = Vec::new();
    for fpath in ordered_paths {
        let rel = to_rel_path(&fpath, &ws_resolved);
        rel_targeted.push(rel.clone());
        let sigs = extract_file_signatures(&fpath, 30);
        if sigs.is_empty() {
            continue;
        }
        sig_blocks.push(format!("#### `{rel}`\n```text\n{}\n```", sigs.join("\n")));
    }

    if !sig_blocks.is_empty() {
        sections.push(format!(
            "### Targeted File Signatures\n{}",
            sig_blocks.join("\n\n")
        ));
    } else if sections.is_empty() {
        sections.push("_No modified or referenced source files detected in workspace._".to_string());
    }

    (sections.join("\n\n"), rel_targeted)
}
