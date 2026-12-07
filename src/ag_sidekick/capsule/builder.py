"""Phase 1 orchestrator: builds the 4-block <2,500-word ag_capsule.md atomically."""

from __future__ import annotations

import json
import os
import tempfile
import time
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

from ag_sidekick.capsule.arch_graph import extract_architecture_context
from ag_sidekick.capsule.code_context import build_targeted_code_context
from ag_sidekick.capsule.transcript import (
    extract_active_question_from_steps,
    extract_last_user_request,
    extract_recent_trail,
    read_tail_steps,
)
from ag_sidekick.config import HARD_MAX_WORDS
from ag_sidekick.platform.paths import get_capsule_path, get_meta_path, get_workspace_capsule_path
from ag_sidekick.redact import redact_text


@dataclass(slots=True)
class CapsuleInput:
    """Inputs for a single Phase 1 capsule build."""

    workspace: Path
    event: str = "manual"
    question_text: str = ""
    transcript_path: Path | None = None
    conversation_id: str = ""
    model_name: str = ""
    last_user_input: str = ""
    extra_files: list[str] = field(default_factory=list)


@dataclass(slots=True)
class CapsuleResult:
    """Result summary produced after writing ag_capsule.md."""

    capsule_path: Path
    meta_path: Path
    word_count: int
    redaction_count: int
    targeted_files: list[str]
    arch_source: str
    build_ms: float
    content: str


def count_words(text: str) -> int:
    """Return whitespace-delimited word count."""
    return len(text.split())


def _trim_to_words(text: str, limit: int, suffix: str = "\n\n_(trimmed to fit word budget)_") -> str:
    words = text.split()
    if len(words) <= limit:
        return text
    keep = max(1, limit - len(suffix.split()))
    return " ".join(words[:keep]) + suffix


def _trim_lines_to_words(text: str, limit: int) -> str:
    if count_words(text) <= limit:
        return text
    lines = text.splitlines()
    kept: list[str] = []
    used = 0
    for ln in lines:
        w = len(ln.split())
        if used + w > max(1, limit - 8):
            break
        kept.append(ln)
        used += w
    if not kept:
        return _trim_to_words(text, limit)
    # Close unclosed fenced code block if trimmed mid-fence
    if sum(1 for ln in kept if ln.strip().startswith("```")) % 2 == 1:
        kept.append("```")
    kept.append("_(trimmed to fit word budget)_")
    return "\n".join(kept)


def _assemble(header: str, b1: str, b2: str, b3: str, b4: str) -> str:
    return (
        f"{header}\n\n"
        f"## 1. Active Question & Options\n\n{b1}\n\n"
        f"## 2. Recent Agent Trail\n\n{b2}\n\n"
        f"## 3. Targeted Code Context\n\n{b3}\n\n"
        f"## 4. Architecture Graph Hook\n\n{b4}\n"
    )


def enforce_word_budget(
    header: str,
    b1: str,
    b2: str,
    b3: str,
    b4: str,
    *,
    max_words: int = 2400,
) -> str:
    """Assemble the 4 blocks and guarantee total word count stays strictly below 2,500."""
    ceiling = max(400, min(max_words, HARD_MAX_WORDS))
    assembled = _assemble(header, b1, b2, b3, b4)
    if count_words(assembled) <= ceiling:
        return assembled

    # Priority 1: trim Block 4 (Architecture Graph Hook)
    if count_words(b4) > 220:
        b4 = _trim_lines_to_words(b4, 220)
        assembled = _assemble(header, b1, b2, b3, b4)
        if count_words(assembled) <= ceiling:
            return assembled

    # Priority 2: trim Block 3 (Targeted Code Context)
    overhead = count_words(_assemble(header, b1, b2, "", b4))
    b3_budget = max(250, ceiling - overhead)
    if count_words(b3) > b3_budget:
        b3 = _trim_lines_to_words(b3, b3_budget)
        assembled = _assemble(header, b1, b2, b3, b4)
        if count_words(assembled) <= ceiling:
            return assembled

    # Priority 3: trim Block 2 (Recent Agent Trail)
    if count_words(b2) > 220:
        b2 = _trim_lines_to_words(b2, 220)
        assembled = _assemble(header, b1, b2, b3, b4)
        if count_words(assembled) <= ceiling:
            return assembled

    # Priority 4: trim Block 1 (Active Question & Options) only if still over
    overhead = count_words(_assemble(header, "", b2, b3, b4))
    b1_budget = max(200, ceiling - overhead)
    if count_words(b1) > b1_budget:
        b1 = _trim_to_words(b1, b1_budget)
        assembled = _assemble(header, b1, b2, b3, b4)

    # Final hard safety clamp
    if count_words(assembled) > ceiling:
        assembled = _trim_to_words(assembled, ceiling)
    return assembled


def atomic_write_text(path: Path, content: str) -> None:
    """Atomically write UTF-8 text via sibling temp file + os.replace()."""
    path.parent.mkdir(parents=True, exist_ok=True)
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=str(path.parent))
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(content)
        os.replace(tmp_path, path)
    except Exception:
        try:
            tmp_path.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def build_capsule(
    inp: CapsuleInput,
    *,
    capsule_path: Path | None = None,
    max_words: int = 2400,
) -> CapsuleResult:
    """Build and atomically write the 4-block local context capsule (0 tokens)."""
    started = time.perf_counter()
    target_path = capsule_path if capsule_path is not None else get_capsule_path()
    workspace = inp.workspace.resolve() if inp.workspace.exists() else inp.workspace

    steps = read_tail_steps(inp.transcript_path) if inp.transcript_path else []

    question_text = inp.question_text.strip()
    if not question_text and steps:
        question_text, _ = extract_active_question_from_steps(steps)
    if not question_text:
        question_text = "_No active question captured yet._"

    trail_lines, trail_files = extract_recent_trail(steps, limit=5) if steps else ([], [])
    last_user = inp.last_user_input.strip() or (extract_last_user_request(steps) if steps else "")

    b2_parts: list[str] = []
    if last_user:
        b2_parts.append(f"**Current User Goal:** {last_user}")
    if trail_lines:
        b2_parts.append("\n".join(trail_lines))
    else:
        b2_parts.append("_No recent tool actions found in transcript._")
    block2 = "\n\n".join(b2_parts)

    block3, targeted_files = build_targeted_code_context(
        workspace,
        question_text,
        trail_files,
        extra_files=inp.extra_files,
    )
    block4, arch_source = extract_architecture_context(workspace, targeted_files, question_text)

    now_iso = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    header_lines = [
        "# Antigravity Context Capsule",
        f"- **Updated:** `{now_iso}` | **Trigger:** `{inp.event}`",
        f"- **Workspace:** `{workspace.name}` (`{workspace}`)",
    ]
    if inp.conversation_id or inp.model_name:
        meta_bits = []
        if inp.conversation_id:
            meta_bits.append(f"**Conversation:** `{inp.conversation_id}`")
        if inp.model_name:
            meta_bits.append(f"**Agent Model:** `{inp.model_name}`")
        header_lines.append("- " + " | ".join(meta_bits))
    header = "\n".join(header_lines)

    # Redact all blocks BEFORE assembling & writing to disk
    redaction_total = 0
    header, n = redact_text(header)
    redaction_total += n
    block1, n = redact_text(question_text)
    redaction_total += n
    block2, n = redact_text(block2)
    redaction_total += n
    block3, n = redact_text(block3)
    redaction_total += n
    block4, n = redact_text(block4)
    redaction_total += n

    final_md = enforce_word_budget(header, block1, block2, block3, block4, max_words=max_words)
    word_count = count_words(final_md)

    # When no explicit override was passed, write BOTH the workspace-scoped capsule
    # (multi-tab isolation) and the global latest ag_capsule.md (for global hotkeys).
    explicit_override = capsule_path is not None or bool(os.environ.get("AG_SIDEKICK_CAPSULE", "").strip())
    if explicit_override:
        primary_path = target_path
        secondary_path: Path | None = None
    else:
        primary_path = get_workspace_capsule_path(workspace)
        secondary_path = target_path if target_path != primary_path else None

    primary_meta = get_meta_path(primary_path)
    atomic_write_text(primary_path, final_md)
    if secondary_path is not None:
        atomic_write_text(secondary_path, final_md)

    build_ms = round((time.perf_counter() - started) * 1000.0, 2)
    preview = " ".join(block1.splitlines()[:2]).strip()
    if len(preview) > 160:
        preview = preview[:157].rstrip() + "..."

    meta = {
        "timestamp": now_iso,
        "event": inp.event,
        "workspace": str(workspace),
        "workspace_name": workspace.name,
        "conversation_id": inp.conversation_id,
        "model_name": inp.model_name,
        "word_count": word_count,
        "max_words": min(max_words, HARD_MAX_WORDS),
        "redaction_count": redaction_total,
        "targeted_files": targeted_files,
        "arch_source": arch_source,
        "build_ms": build_ms,
        "question_preview": preview,
    }
    meta_json = json.dumps(meta, indent=2, ensure_ascii=False) + "\n"
    atomic_write_text(primary_meta, meta_json)
    if secondary_path is not None:
        atomic_write_text(get_meta_path(secondary_path), meta_json)

    return CapsuleResult(
        capsule_path=primary_path,
        meta_path=primary_meta,
        word_count=word_count,
        redaction_count=redaction_total,
        targeted_files=targeted_files,
        arch_source=arch_source,
        build_ms=build_ms,
        content=final_md,
    )
