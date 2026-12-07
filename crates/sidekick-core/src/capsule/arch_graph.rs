//! Auto-detect local architecture graph (`graphify-out/` or `ARCHITECTURE.md`).

use crate::platform::paths::normalize_rel_path;
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

pub const MAX_GRAPH_JSON_BYTES: u64 = 8 * 1024 * 1024;

const ARCH_DOC_CANDIDATES: &[&str] = &[
    "ARCHITECTURE.md",
    "docs/ARCHITECTURE.md",
    "docs/architecture.md",
    ".agents/architecture.md",
    "DESIGN.md",
];

fn word_token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]{3,}").unwrap())
}

fn node_matches_files(
    source_file: &str,
    targeted_norm: &HashSet<String>,
    targeted_basenames: &HashSet<String>,
) -> bool {
    if source_file.is_empty() {
        return false;
    }
    let norm = normalize_rel_path(source_file);
    if targeted_norm.contains(&norm) {
        return true;
    }
    for target in targeted_norm {
        if norm.ends_with(&format!("/{target}")) || target.ends_with(&format!("/{norm}")) {
            return true;
        }
    }
    let base = norm.rsplit('/').next().unwrap_or("");
    targeted_basenames.contains(base)
}

fn extract_from_graphify_json(
    graph_path: &Path,
    targeted_files: &[String],
    question_text: &str,
    max_edges: usize,
) -> String {
    let Ok(meta) = graph_path.metadata() else {
        return String::new();
    };
    if meta.len() > MAX_GRAPH_JSON_BYTES {
        return String::new();
    }
    let Ok(raw) = std::fs::read_to_string(graph_path) else {
        return String::new();
    };
    let Ok(data) = serde_json::from_str::<Value>(&raw) else {
        return String::new();
    };
    let Some(obj) = data.as_object() else {
        return String::new();
    };
    let Some(raw_nodes) = obj.get("nodes").and_then(|v| v.as_array()) else {
        return String::new();
    };
    let raw_edges = obj
        .get("links")
        .or_else(|| obj.get("edges"))
        .and_then(|v| v.as_array());

    let mut nodes_by_id: HashMap<String, &Value> = HashMap::new();
    for n in raw_nodes {
        if let Some(id_val) = n.get("id") {
            let id_str = match id_val {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            nodes_by_id.insert(id_str, n);
        }
    }

    let targeted_norm: HashSet<String> = targeted_files
        .iter()
        .filter(|f| !f.is_empty())
        .map(|f| normalize_rel_path(f))
        .collect();
    let targeted_basenames: HashSet<String> = targeted_norm
        .iter()
        .filter_map(|p| p.rsplit('/').next().map(str::to_string))
        .collect();
    let q_lower = question_text.to_ascii_lowercase();

    let mut seed_ids: HashSet<String> = HashSet::new();
    let mut communities: HashMap<String, usize> = HashMap::new();

    for (nid, node) in &nodes_by_id {
        let src_file = node
            .get("source_file")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let label = node
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or(nid.as_str());
        let mut matched = node_matches_files(src_file, &targeted_norm, &targeted_basenames);
        if !matched && label.len() >= 4 {
            let pat = format!(r"\b{}\b", regex::escape(&label.to_ascii_lowercase()));
            if let Ok(re) = Regex::new(&pat) {
                if re.is_match(&q_lower) {
                    matched = true;
                }
            }
        }
        if matched {
            seed_ids.insert(nid.clone());
            let cname = node
                .get("community_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if !cname.is_empty() {
                *communities.entry(cname.to_string()).or_insert(0) += 1;
            }
        }
    }

    if seed_ids.is_empty() {
        return String::new();
    }

    let mut edge_lines: Vec<String> = Vec::new();
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();
    if let Some(edges) = raw_edges {
        for edge in edges {
            let Some(eobj) = edge.as_object() else {
                continue;
            };
            let src = eobj
                .get("source")
                .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                .unwrap_or_default();
            let dst = eobj
                .get("target")
                .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                .unwrap_or_default();
            if !seed_ids.contains(&src) && !seed_ids.contains(&dst) {
                continue;
            }
            let rel = eobj
                .get("relation")
                .or_else(|| eobj.get("type"))
                .and_then(|v| v.as_str())
                .unwrap_or("related_to")
                .to_string();
            if !seen_edges.insert((src.clone(), rel.clone(), dst.clone())) {
                continue;
            }

            let src_node = nodes_by_id.get(&src);
            let dst_node = nodes_by_id.get(&dst);
            let src_lbl = src_node
                .and_then(|n| n.get("label"))
                .and_then(|v| v.as_str())
                .unwrap_or(src.as_str());
            let dst_lbl = dst_node
                .and_then(|n| n.get("label"))
                .and_then(|v| v.as_str())
                .unwrap_or(dst.as_str());
            let src_f = normalize_rel_path(
                src_node
                    .and_then(|n| n.get("source_file"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            );
            let dst_f = normalize_rel_path(
                dst_node
                    .and_then(|n| n.get("source_file"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            );
            let src_tag = if src_f.is_empty() {
                String::new()
            } else {
                format!(" (`{src_f}`)")
            };
            let dst_tag = if dst_f.is_empty() {
                String::new()
            } else {
                format!(" (`{dst_f}`)")
            };
            edge_lines.push(format!(
                "- `{src_lbl}`{src_tag} --[{rel}]--> `{dst_lbl}`{dst_tag}"
            ));
            if edge_lines.len() >= max_edges {
                break;
            }
        }
    }

    let mut parts = vec![format!(
        "_Source: `graphify-out/graph.json` ({} matched node(s))_",
        seed_ids.len()
    )];
    if !communities.is_empty() {
        let mut comm_list: Vec<(String, usize)> = communities.into_iter().collect();
        comm_list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top: String = comm_list
            .into_iter()
            .take(5)
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
            .join(", ");
        parts.push(format!("**Communities:** {top}"));
    }
    if !edge_lines.is_empty() {
        parts.push(format!("**Direct Dependencies:**\n{}", edge_lines.join("\n")));
    } else {
        let mut sorted_ids: Vec<&String> = seed_ids.iter().collect();
        sorted_ids.sort();
        let labels: Vec<String> = sorted_ids
            .into_iter()
            .take(10)
            .map(|nid| {
                let lbl = nodes_by_id
                    .get(nid)
                    .and_then(|n| n.get("label"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(nid.as_str());
                format!("`{lbl}`")
            })
            .collect();
        parts.push(format!("**Matched Nodes:** {}", labels.join(", ")));
    }

    parts.join("\n\n")
}

fn extract_from_markdown_doc(
    doc_path: &Path,
    rel_label: &str,
    targeted_files: &[String],
    question_text: &str,
    max_words: usize,
) -> String {
    let Ok(content) = std::fs::read_to_string(doc_path) else {
        return String::new();
    };
    if content.trim().is_empty() {
        return String::new();
    }

    let mut keywords: HashSet<String> = HashSet::new();
    for f in targeted_files {
        if let Some(stem) = Path::new(f).file_stem().and_then(|s| s.to_str()) {
            if stem.len() >= 3 {
                keywords.insert(stem.to_ascii_lowercase());
            }
        }
    }
    for m in word_token_re().find_iter(question_text) {
        keywords.insert(m.as_str().to_ascii_lowercase());
    }

    let lines: Vec<&str> = content.lines().collect();
    let mut matched_lines: Vec<String> = Vec::new();
    let mut current_heading = String::new();
    let mut heading_emitted = false;

    for line in &lines {
        let stripped = line.trim();
        if stripped.starts_with('#') {
            current_heading = stripped.to_string();
            heading_emitted = false;
            continue;
        }
        let low = stripped.to_ascii_lowercase();
        if !stripped.is_empty() && keywords.iter().any(|kw| low.contains(kw.as_str())) {
            if !current_heading.is_empty() && !heading_emitted {
                matched_lines.push(current_heading.clone());
                heading_emitted = true;
            }
            matched_lines.push(stripped.to_string());
        }
    }

    if matched_lines.is_empty() {
        matched_lines = lines
            .iter()
            .take(25)
            .map(|ln| ln.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
    }

    let mut word_count = 0usize;
    let mut out_lines = vec![format!("_Source: `{rel_label}`_")];
    for ln in matched_lines {
        let w = ln.split_whitespace().count();
        if word_count + w > max_words {
            break;
        }
        word_count += w;
        out_lines.push(ln);
    }

    out_lines.join("\n")
}

/// Auto-detect local architecture graph or summary docs.
/// Returns `(markdown_section, source_name)`.
pub fn extract_architecture_context(
    workspace: &Path,
    targeted_files: &[String],
    question_text: &str,
    max_edges: usize,
) -> (String, String) {
    let fallback = (
        "_No local architecture graph detected (`graphify-out/` or `ARCHITECTURE.md`)._".to_string(),
        "none".to_string(),
    );
    if !workspace.is_dir() {
        return fallback;
    }

    let graph_json = workspace.join("graphify-out").join("graph.json");
    if graph_json.is_file() {
        let extracted =
            extract_from_graphify_json(&graph_json, targeted_files, question_text, max_edges);
        if !extracted.is_empty() {
            return (extracted, "graphify-out/graph.json".to_string());
        }
    }

    let graph_report = workspace.join("graphify-out").join("GRAPH_REPORT.md");
    if graph_report.is_file() {
        let extracted = extract_from_markdown_doc(
            &graph_report,
            "graphify-out/GRAPH_REPORT.md",
            targeted_files,
            question_text,
            220,
        );
        if !extracted.is_empty() {
            return (extracted, "graphify-out/GRAPH_REPORT.md".to_string());
        }
    }

    for rel_doc in ARCH_DOC_CANDIDATES {
        let doc_path = workspace.join(rel_doc);
        if doc_path.is_file() {
            let extracted =
                extract_from_markdown_doc(&doc_path, rel_doc, targeted_files, question_text, 220);
            if !extracted.is_empty() {
                return (extracted, (*rel_doc).to_string());
            }
        }
    }

    fallback
}
