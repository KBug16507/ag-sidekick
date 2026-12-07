"""Tests for local architecture graph auto-detection (graphify-out/ & ARCHITECTURE.md)."""

from __future__ import annotations

import json
from pathlib import Path

from ag_sidekick.capsule.arch_graph import extract_architecture_context


def test_graphify_json_links_schema(tmp_path: Path) -> None:
    out_dir = tmp_path / "graphify-out"
    out_dir.mkdir()
    graph = {
        "nodes": [
            {"id": "n1", "label": "AuthService", "source_file": "src/auth.py", "community_name": "Auth Core"},
            {"id": "n2", "label": "TokenStore", "source_file": "src/store.py", "community_name": "Persistence"},
            {"id": "n3", "label": "Unrelated", "source_file": "src/other.py", "community_name": "Misc"},
        ],
        "links": [
            {"source": "n1", "target": "n2", "relation": "calls"},
            {"source": "n3", "target": "n2", "relation": "imports"},
        ],
    }
    (out_dir / "graph.json").write_text(json.dumps(graph), encoding="utf-8")

    md, source = extract_architecture_context(
        tmp_path,
        targeted_files=["src/auth.py"],
        question_text="Should AuthService cache tokens?",
    )
    assert source == "graphify-out/graph.json"
    assert "Auth Core" in md
    assert "AuthService" in md
    assert "TokenStore" in md
    assert "--[calls]-->" in md


def test_graphify_json_edges_schema(tmp_path: Path) -> None:
    out_dir = tmp_path / "graphify-out"
    out_dir.mkdir()
    graph = {
        "nodes": [
            {"id": "a", "label": "Router", "source_file": "api/router.ts"},
            {"id": "b", "label": "Middleware", "source_file": "api/mw.ts"},
        ],
        "edges": [
            {"source": "a", "target": "b", "relation": "uses"},
        ],
    }
    (out_dir / "graph.json").write_text(json.dumps(graph), encoding="utf-8")

    md, source = extract_architecture_context(
        tmp_path,
        targeted_files=["api/router.ts"],
        question_text="Update Router?",
    )
    assert source == "graphify-out/graph.json"
    assert "--[uses]-->" in md


def test_graph_report_and_architecture_doc_fallback(tmp_path: Path) -> None:
    (tmp_path / "ARCHITECTURE.md").write_text(
        "# System Architecture\n\n## Billing\nThe BillingEngine talks to Stripe via webhooks.\n",
        encoding="utf-8",
    )
    md, source = extract_architecture_context(
        tmp_path,
        targeted_files=["src/billing.py"],
        question_text="How should BillingEngine handle retries?",
    )
    assert source == "ARCHITECTURE.md"
    assert "BillingEngine" in md


def test_missing_arch_graph_returns_clean_notice(tmp_path: Path) -> None:
    md, source = extract_architecture_context(tmp_path, [], "Anything?")
    assert source == "none"
    assert "No local architecture graph detected" in md
