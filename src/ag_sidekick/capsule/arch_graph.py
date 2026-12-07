"""Auto-detect local architecture graph (graphify-out/ or ARCHITECTURE.md)."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from ag_sidekick.platform.paths import normalize_rel_path

MAX_GRAPH_JSON_BYTES = 8 * 1024 * 1024
_ARCH_DOC_CANDIDATES = (
    "ARCHITECTURE.md",
    "docs/ARCHITECTURE.md",
    "docs/architecture.md",
    ".agents/architecture.md",
    "DESIGN.md",
)


def _node_matches_files(source_file: str, targeted_norm: set[str], targeted_basenames: set[str]) -> bool:
    if not source_file:
        return False
    norm = normalize_rel_path(source_file)
    if norm in targeted_norm:
        return True
    for target in targeted_norm:
        if norm.endswith("/" + target) or target.endswith("/" + norm):
            return True
    base = norm.rsplit("/", 1)[-1]
    return base in targeted_basenames


def _extract_from_graphify_json(
    graph_path: Path,
    targeted_files: list[str],
    question_text: str,
    max_edges: int = 20,
) -> str:
    try:
        if graph_path.stat().st_size > MAX_GRAPH_JSON_BYTES:
            return ""
        data = json.loads(graph_path.read_text(encoding="utf-8", errors="replace"))
    except Exception:
        return ""

    if not isinstance(data, dict):
        return ""

    raw_nodes = data.get("nodes") or []
    raw_edges = data.get("links") or data.get("edges") or []
    if not isinstance(raw_nodes, list):
        return ""

    nodes_by_id: dict[str, dict[str, Any]] = {}
    for n in raw_nodes:
        if isinstance(n, dict) and n.get("id") is not None:
            nodes_by_id[str(n["id"])] = n

    targeted_norm = {normalize_rel_path(f) for f in targeted_files if f}
    targeted_basenames = {p.rsplit("/", 1)[-1] for p in targeted_norm}
    q_lower = question_text.lower()

    seed_ids: set[str] = set()
    communities: dict[str, int] = {}

    for nid, node in nodes_by_id.items():
        src_file = str(node.get("source_file") or "")
        label = str(node.get("label") or nid)
        matched = _node_matches_files(src_file, targeted_norm, targeted_basenames)
        if not matched and len(label) >= 4 and re.search(rf"\b{re.escape(label.lower())}\b", q_lower):
            matched = True
        if matched:
            seed_ids.add(nid)
            cname = str(node.get("community_name") or "").strip()
            if cname:
                communities[cname] = communities.get(cname, 0) + 1

    if not seed_ids:
        return ""

    edge_lines: list[str] = []
    seen_edges: set[tuple[str, str, str]] = set()
    if isinstance(raw_edges, list):
        for edge in raw_edges:
            if not isinstance(edge, dict):
                continue
            src = str(edge.get("source") or "")
            dst = str(edge.get("target") or "")
            if src not in seed_ids and dst not in seed_ids:
                continue
            rel = str(edge.get("relation") or edge.get("type") or "related_to")
            key = (src, rel, dst)
            if key in seen_edges:
                continue
            seen_edges.add(key)

            src_node = nodes_by_id.get(src, {})
            dst_node = nodes_by_id.get(dst, {})
            src_lbl = str(src_node.get("label") or src)
            dst_lbl = str(dst_node.get("label") or dst)
            src_f = normalize_rel_path(str(src_node.get("source_file") or ""))
            dst_f = normalize_rel_path(str(dst_node.get("source_file") or ""))
            src_tag = f" (`{src_f}`)" if src_f else ""
            dst_tag = f" (`{dst_f}`)" if dst_f else ""
            edge_lines.append(f"- `{src_lbl}`{src_tag} --[{rel}]--> `{dst_lbl}`{dst_tag}")
            if len(edge_lines) >= max_edges:
                break

    parts: list[str] = [f"_Source: `graphify-out/graph.json` ({len(seed_ids)} matched node(s))_"]
    if communities:
        top_comms = ", ".join(sorted(communities, key=communities.get, reverse=True)[:5])  # type: ignore[arg-type]
        parts.append(f"**Communities:** {top_comms}")
    if edge_lines:
        parts.append("**Direct Dependencies:**\n" + "\n".join(edge_lines))
    else:
        matched_labels = [str(nodes_by_id[nid].get("label") or nid) for nid in sorted(seed_ids)[:10]]
        parts.append("**Matched Nodes:** " + ", ".join(f"`{lbl}`" for lbl in matched_labels))

    return "\n\n".join(parts)


def _extract_from_markdown_doc(
    doc_path: Path,
    rel_label: str,
    targeted_files: list[str],
    question_text: str,
    max_words: int = 220,
) -> str:
    try:
        content = doc_path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""

    if not content.strip():
        return ""

    keywords = {
        Path(f).stem.lower()
        for f in targeted_files
        if len(Path(f).stem) >= 3
    }
    for token in re.findall(r"[A-Za-z_][A-Za-z0-9_]{3,}", question_text):
        keywords.add(token.lower())

    lines = content.splitlines()
    matched_lines: list[str] = []
    current_heading = ""
    heading_emitted = False

    for line in lines:
        stripped = line.strip()
        if stripped.startswith("#"):
            current_heading = stripped
            heading_emitted = False
            continue
        low = stripped.lower()
        if stripped and any(kw in low for kw in keywords):
            if current_heading and not heading_emitted:
                matched_lines.append(current_heading)
                heading_emitted = True
            matched_lines.append(stripped)

    if not matched_lines:
        # Fallback to top overview lines (first headings + summary)
        matched_lines = [ln.strip() for ln in lines[:25] if ln.strip()]

    words: list[str] = []
    out_lines: list[str] = [f"_Source: `{rel_label}`_"]
    for ln in matched_lines:
        w = ln.split()
        if len(words) + len(w) > max_words:
            break
        words.extend(w)
        out_lines.append(ln)

    return "\n".join(out_lines)


def extract_architecture_context(
    workspace: Path,
    targeted_files: list[str],
    question_text: str,
    *,
    max_edges: int = 20,
) -> tuple[str, str]:
    """Auto-detect local architecture graph or summary docs.

    Returns (markdown_section, source_name).
    """
    if not workspace.is_dir():
        return "_No local architecture graph detected (`graphify-out/` or `ARCHITECTURE.md`)._", "none"

    graph_json = workspace / "graphify-out" / "graph.json"
    if graph_json.is_file():
        extracted = _extract_from_graphify_json(graph_json, targeted_files, question_text, max_edges=max_edges)
        if extracted:
            return extracted, "graphify-out/graph.json"

    graph_report = workspace / "graphify-out" / "GRAPH_REPORT.md"
    if graph_report.is_file():
        extracted = _extract_from_markdown_doc(
            graph_report,
            "graphify-out/GRAPH_REPORT.md",
            targeted_files,
            question_text,
        )
        if extracted:
            return extracted, "graphify-out/GRAPH_REPORT.md"

    for rel_doc in _ARCH_DOC_CANDIDATES:
        doc_path = workspace / rel_doc
        if doc_path.is_file():
            extracted = _extract_from_markdown_doc(doc_path, rel_doc, targeted_files, question_text)
            if extracted:
                return extracted, rel_doc

    return "_No local architecture graph detected (`graphify-out/` or `ARCHITECTURE.md`)._", "none"
