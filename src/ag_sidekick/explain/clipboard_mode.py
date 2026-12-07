"""Phase 2 — Mode A: Zero-Quota Clipboard Handoff (`ag-sidekick copy`)."""

from __future__ import annotations

import json
import sys
from pathlib import Path

from ag_sidekick.capsule.builder import CapsuleInput, build_capsule, count_words
from ag_sidekick.capsule.transcript import discover_latest_transcript
from ag_sidekick.config import SidekickConfig
from ag_sidekick.platform.clipboard import copy_to_clipboard
from ag_sidekick.platform.notify import send_notification
from ag_sidekick.platform.paths import get_meta_path
from ag_sidekick.prompts import build_clipboard_prompt
from ag_sidekick.redact import redact_text


def resolve_effective_workspace(capsule_path: Path, workspace: Path | None) -> tuple[Path, bool]:
    """Resolve (workspace_path, is_known_workspace) from explicit arg or capsule metadata."""
    if workspace is not None:
        return workspace.resolve(), True
    meta_path = get_meta_path(capsule_path)
    if meta_path.is_file():
        try:
            meta = json.loads(meta_path.read_text(encoding="utf-8", errors="replace"))
            raw_ws = str(meta.get("workspace") or "").strip() if isinstance(meta, dict) else ""
            if raw_ws:
                ws_candidate = Path(raw_ws)
                if ws_candidate.is_dir():
                    return ws_candidate.resolve(), True
        except Exception:
            pass
    return Path.cwd().resolve(), False


def load_or_build_capsule(
    cfg: SidekickConfig,
    *,
    refresh: bool = False,
    workspace: Path | None = None,
) -> tuple[str, int]:
    """Load ag_capsule.md, or lazily build it locally (0 tokens) if missing/refresh."""
    capsule_path = cfg.capsule_path
    if refresh or not capsule_path.is_file():
        ws, is_known_ws = resolve_effective_workspace(capsule_path, workspace)
        transcript = discover_latest_transcript(ws)
        if transcript is None and not is_known_ws:
            transcript = discover_latest_transcript(None)
        res = build_capsule(
            CapsuleInput(
                workspace=ws,
                event="on_demand_refresh" if refresh else "on_demand_init",
                transcript_path=transcript,
            ),
            capsule_path=capsule_path if cfg.capsule_explicit else None,
            max_words=cfg.clamped_max_words(),
        )
        if not cfg.capsule_explicit and workspace is not None:
            cfg.capsule_path = res.capsule_path
        return res.content, res.redaction_count

    raw = capsule_path.read_text(encoding="utf-8", errors="replace")
    return raw, 0


def run_copy_mode(
    cfg: SidekickConfig,
    *,
    refresh: bool = False,
    to_stdout: bool = False,
    notify: bool = True,
    workspace: Path | None = None,
) -> int:
    """Wrap ag_capsule.md with the interpreter prompt, redact, copy to clipboard, and notify."""
    capsule_md, build_redactions = load_or_build_capsule(cfg, refresh=refresh, workspace=workspace)
    prompt = build_clipboard_prompt(capsule_md, lang=cfg.lang)

    # Defense-in-depth second redaction pass before anything touches clipboard or stdout.
    safe_prompt, extra_redactions = redact_text(prompt)
    total_redactions = build_redactions + extra_redactions
    words = count_words(safe_prompt)

    if to_stdout:
        sys.stdout.write(safe_prompt)
        if not safe_prompt.endswith("\n"):
            sys.stdout.write("\n")
        sys.stdout.flush()
        return 0

    ok, detail = copy_to_clipboard(safe_prompt)
    if not ok:
        sys.stderr.write(f"[ag-sidekick] clipboard copy failed: {detail}\n")
        sys.stderr.write("Tip: run `ag-sidekick copy --stdout` or install a system clipboard utility.\n")
        return 1

    if notify:
        if cfg.lang == "en":
            send_notification(
                "ag-sidekick · Context Copied",
                f"~{words} words ready — press Ctrl+V into Gemini Web (0 tokens).",
            )
        else:
            send_notification(
                "ag-sidekick · Đã copy ngữ cảnh",
                f"~{words} từ đã sẵn sàng — bấm Ctrl+V vào Gemini Web (0 token).",
            )

    redact_note = f", redacted={total_redactions}" if total_redactions else ""
    sys.stderr.write(
        f"[ag-sidekick] copied ~{words} words via {detail}{redact_note} "
        f"(capsule: {cfg.capsule_path})\n"
    )
    return 0
