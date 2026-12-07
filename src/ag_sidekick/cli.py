"""Fast CLI dispatcher for ag-sidekick with lazy subcommand imports (<100ms Phase 1)."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
from datetime import datetime, timezone
from pathlib import Path

from ag_sidekick import __version__

HOOK_ENTRY_KEY = "ag-sidekick-capsule"


def _cmd_hook(_args: argparse.Namespace) -> int:
    from ag_sidekick.capture.hook_handler import main as hook_main

    return hook_main()


def _cmd_build(args: argparse.Namespace) -> int:
    from ag_sidekick.capsule.builder import CapsuleInput, build_capsule
    from ag_sidekick.capsule.transcript import discover_latest_transcript
    from ag_sidekick.config import load_config

    ws = Path(args.workspace).resolve()
    cfg = load_config(capsule_override=args.capsule, workspace=ws, max_words_override=args.max_words)
    tr = Path(args.transcript).expanduser() if args.transcript else discover_latest_transcript(ws)

    res = build_capsule(
        CapsuleInput(
            workspace=ws,
            event="manual:build",
            question_text=args.question or "",
            transcript_path=tr,
            extra_files=list(args.file or []),
        ),
        capsule_path=cfg.capsule_path if cfg.capsule_explicit else None,
        max_words=cfg.clamped_max_words(),
    )
    sys.stdout.write(
        f"Built capsule -> {res.capsule_path} "
        f"({res.word_count} words, {res.build_ms:.1f}ms, redacted={res.redaction_count}, "
        f"files={len(res.targeted_files)}, arch={res.arch_source})\n"
    )
    return 0


def _cmd_watch(args: argparse.Namespace) -> int:
    from ag_sidekick.capture.log_watcher import watch_loop
    from ag_sidekick.config import load_config

    ws = Path(args.workspace).resolve()
    cfg = load_config(capsule_override=args.capsule, workspace=ws)
    tr = Path(args.transcript).expanduser() if args.transcript else None
    return watch_loop(
        workspace=ws,
        transcript_path=tr,
        capsule_path=cfg.capsule_path if cfg.capsule_explicit else None,
        interval=args.interval,
        once=args.once,
        max_words=cfg.clamped_max_words(),
    )


def _cmd_wrap(args: argparse.Namespace) -> int:
    from ag_sidekick.capture.pty_wrapper import run_pty_wrap
    from ag_sidekick.config import load_config

    ws = Path(args.workspace).resolve()
    cfg = load_config(capsule_override=args.capsule, workspace=ws)
    cmd = list(args.command or [])
    if cmd and cmd[0] == "--":
        cmd = cmd[1:]
    if not cmd:
        cmd = ["agy"]
    return run_pty_wrap(
        cmd,
        workspace=ws,
        capsule_path=cfg.capsule_path if cfg.capsule_explicit else None,
        max_words=cfg.clamped_max_words(),
    )


def _cmd_copy(args: argparse.Namespace) -> int:
    from ag_sidekick.config import load_config
    from ag_sidekick.explain.clipboard_mode import run_copy_mode

    ws = Path(args.workspace).resolve() if args.workspace else None
    cfg = load_config(capsule_override=args.capsule, workspace=ws, lang_override=args.lang)
    return run_copy_mode(
        cfg,
        refresh=args.refresh,
        to_stdout=args.stdout,
        notify=not args.no_notify,
        workspace=ws,
    )


def _cmd_ask(args: argparse.Namespace) -> int:
    from ag_sidekick.config import load_config
    from ag_sidekick.platform.popup import detect_popup_backend, launch_popup

    ws = Path(args.workspace).resolve() if args.workspace else None
    cfg = load_config(
        capsule_override=args.capsule,
        workspace=ws,
        lang_override=args.lang,
        provider_override=args.provider,
        model_override=args.model,
        deep_model_override=args.deep_model,
        base_url_override=args.base_url,
    )
    in_popup = os.environ.get("AG_SIDEKICK_IN_POPUP") == "1"

    should_popup = False
    if not args.inline and not in_popup:
        if args.popup:
            should_popup = True
        elif os.environ.get("TMUX") and shutil.which("tmux"):
            should_popup = True
        elif not sys.stdin.isatty() and detect_popup_backend(cfg.terminal_cmd) != "inline":
            should_popup = True

    if should_popup:
        exe = shutil.which("ag-sidekick")
        re_cmd = [exe] if exe else [sys.executable, "-m", "ag_sidekick"]
        re_cmd.extend(["ask", "--inline"])
        if args.capsule:
            re_cmd.extend(["--capsule", str(Path(args.capsule).expanduser().resolve())])
        if args.lang:
            re_cmd.extend(["--lang", args.lang])
        if args.provider:
            re_cmd.extend(["--provider", args.provider])
        if args.model:
            re_cmd.extend(["--model", args.model])
        if args.deep_model:
            re_cmd.extend(["--deep-model", args.deep_model])
        if args.base_url:
            re_cmd.extend(["--base-url", args.base_url])
        if ws is not None:
            re_cmd.extend(["--workspace", str(ws)])
        if args.refresh:
            re_cmd.append("--refresh")
        if args.auto:
            re_cmd.append("--auto")
        if args.question:
            re_cmd.extend(["--", " ".join(args.question)])

        ok, backend = launch_popup(re_cmd, terminal_override=cfg.terminal_cmd)
        if ok:
            if backend != "tmux":
                sys.stderr.write(f"[ag-sidekick] opened read-only popup via {backend}\n")
            return 0
        sys.stderr.write(f"[ag-sidekick] popup ({backend}) unavailable, falling back to inline TUI.\n")

    from ag_sidekick.explain.tui import run_ask_tui

    initial_q = " ".join(args.question or []).strip()
    auto_explain = bool(args.auto and not args.no_auto)
    return run_ask_tui(
        cfg,
        initial_question=initial_q,
        refresh=args.refresh,
        auto_explain=auto_explain,
        workspace=ws,
    )


def _format_age(iso_ts: str) -> str:
    if not iso_ts:
        return "unknown"
    try:
        dt = datetime.fromisoformat(iso_ts.replace("Z", "+00:00"))
        delta = max(0, int((datetime.now(timezone.utc) - dt).total_seconds()))
        if delta < 60:
            return f"{delta}s ago"
        if delta < 3600:
            return f"{delta // 60}m {delta % 60}s ago"
        return f"{delta // 3600}h {(delta % 3600) // 60}m ago"
    except Exception:
        return iso_ts


def _hook_installed_in(hooks_path: Path) -> bool:
    if not hooks_path.is_file():
        return False
    try:
        data = json.loads(hooks_path.read_text(encoding="utf-8", errors="replace"))
        return isinstance(data, dict) and HOOK_ENTRY_KEY in data
    except Exception:
        return False


def _cmd_status(args: argparse.Namespace) -> int:
    from ag_sidekick.capsule.builder import count_words
    from ag_sidekick.config import load_config, resolve_provider_and_model
    from ag_sidekick.explain.llm import has_llm_credentials
    from ag_sidekick.platform.clipboard import detect_clipboard_backend
    from ag_sidekick.platform.notify import detect_notify_backend
    from ag_sidekick.platform.paths import get_global_hooks_path, get_meta_path
    from ag_sidekick.platform.popup import detect_popup_backend

    ws = Path(args.workspace).resolve() if args.workspace else None
    cfg = load_config(capsule_override=args.capsule, workspace=ws)
    capsule_path = cfg.capsule_path
    meta_path = get_meta_path(capsule_path)
    exists = capsule_path.is_file()

    meta: dict[str, object] = {}
    if meta_path.is_file():
        try:
            loaded = json.loads(meta_path.read_text(encoding="utf-8", errors="replace"))
            if isinstance(loaded, dict):
                meta = loaded
        except Exception:
            meta = {}

    word_count = 0
    if exists:
        if isinstance(meta.get("word_count"), int):
            word_count = int(meta["word_count"])
        else:
            word_count = count_words(capsule_path.read_text(encoding="utf-8", errors="replace"))

    provider, model, base_url = resolve_provider_and_model(cfg)
    creds_ok, _ = has_llm_credentials(cfg)
    global_hooks = get_global_hooks_path()
    project_hooks = (ws or Path.cwd()) / ".agents" / "hooks.json"

    status_obj = {
        "version": __version__,
        "capsule_path": str(capsule_path),
        "capsule_exists": exists,
        "word_count": word_count,
        "within_budget": word_count < 2500,
        "updated": meta.get("timestamp", ""),
        "age": _format_age(str(meta.get("timestamp", ""))) if exists else "none",
        "trigger": meta.get("event", ""),
        "workspace": meta.get("workspace", ""),
        "redaction_count": meta.get("redaction_count", 0),
        "targeted_files": meta.get("targeted_files", []),
        "arch_source": meta.get("arch_source", "none"),
        "build_ms": meta.get("build_ms", None),
        "question_preview": meta.get("question_preview", ""),
        "backends": {
            "clipboard": detect_clipboard_backend(),
            "notify": detect_notify_backend(),
            "popup": detect_popup_backend(cfg.terminal_cmd),
        },
        "llm": {
            "provider": provider,
            "model": model,
            "deep_model": cfg.agy_deep_model if provider == "agy" else model,
            "base_url": base_url,
            "credentials_configured": creds_ok,
        },
        "hooks": {
            "global_path": str(global_hooks),
            "global_installed": _hook_installed_in(global_hooks),
            "project_path": str(project_hooks),
            "project_installed": _hook_installed_in(project_hooks),
        },
    }

    if args.json:
        sys.stdout.write(json.dumps(status_obj, indent=2, ensure_ascii=False) + "\n")
        return 0

    budget_badge = "OK (<2500w)" if status_obj["within_budget"] else "OVER BUDGET"
    lines = [
        f"ag-sidekick v{__version__}",
        f"  Capsule:    {capsule_path} ({'present' if exists else 'not built yet'})",
    ]
    if exists:
        lines.extend(
            [
                f"  Size:       {word_count} words [{budget_badge}]"
                + (f" | built in {meta.get('build_ms')}ms" if meta.get("build_ms") is not None else ""),
                f"  Updated:    {status_obj['age']} ({status_obj['trigger'] or 'unknown'})",
                f"  Workspace:  {status_obj['workspace'] or 'unknown'}",
                f"  Redactions: {status_obj['redaction_count']}",
                f"  Arch Graph: {status_obj['arch_source']}",
                f"  Files:      {', '.join(status_obj['targeted_files']) if status_obj['targeted_files'] else '(none)'}",
            ]
        )
        if status_obj["question_preview"]:
            lines.append(f"  Question:   {status_obj['question_preview']}")

    lines.extend(
        [
            f"  Backends:   clipboard={status_obj['backends']['clipboard'] or 'none'}, "
            f"notify={status_obj['backends']['notify'] or 'none'}, "
            f"popup={status_obj['backends']['popup']}",
            f"  Mode B LLM: {provider}/{model}"
            + (f" (deep: {cfg.agy_deep_model})" if provider == "agy" else "")
            + f" ({'ready' if creds_ok else 'API key not set'})",
            f"  Hooks:      global={'installed' if status_obj['hooks']['global_installed'] else 'not installed'}, "
            f"project={'installed' if status_obj['hooks']['project_installed'] else 'not installed'}",
        ]
    )
    sys.stdout.write("\n".join(lines) + "\n")
    return 0


def _cmd_install_hooks(args: argparse.Namespace) -> int:
    from ag_sidekick.capsule.builder import atomic_write_text
    from ag_sidekick.platform.paths import get_global_hooks_path

    if args.global_hooks:
        hooks_path = get_global_hooks_path()
    else:
        hooks_path = Path(args.project).resolve() / ".agents" / "hooks.json"

    existing: dict[str, object] = {}
    if hooks_path.is_file():
        try:
            parsed = json.loads(hooks_path.read_text(encoding="utf-8", errors="replace"))
        except Exception as exc:
            sys.stderr.write(f"[ag-sidekick] failed to parse existing {hooks_path}: {exc}\n")
            return 1
        if not isinstance(parsed, dict):
            sys.stderr.write(f"[ag-sidekick] existing {hooks_path} must contain a JSON object.\n")
            return 1
        existing = parsed

    if args.uninstall:
        if HOOK_ENTRY_KEY in existing:
            del existing[HOOK_ENTRY_KEY]
            atomic_write_text(hooks_path, json.dumps(existing, indent=2, ensure_ascii=False) + "\n")
            sys.stdout.write(f"Removed '{HOOK_ENTRY_KEY}' from {hooks_path}\n")
        else:
            sys.stdout.write(f"'{HOOK_ENTRY_KEY}' was not present in {hooks_path}\n")
        return 0

    if args.command:
        hook_cmd = args.command
    elif (found_hook := shutil.which("ag-sidekick-hook")):
        hook_cmd = f'"{found_hook}"' if " " in found_hook else found_hook
    else:
        hook_cmd = f'"{sys.executable}" -m ag_sidekick.capture.hook_handler'

    existing[HOOK_ENTRY_KEY] = {
        "PreToolUse": [
            {
                "matcher": "ask_question|ask_user|request_user_input",
                "hooks": [
                    {
                        "type": "command",
                        "command": hook_cmd,
                        "timeout": 5,
                    }
                ],
            }
        ],
        "Stop": [
            {
                "type": "command",
                "command": hook_cmd,
                "timeout": 5,
            }
        ],
    }

    atomic_write_text(hooks_path, json.dumps(existing, indent=2, ensure_ascii=False) + "\n")
    sys.stdout.write(f"Installed '{HOOK_ENTRY_KEY}' into {hooks_path} (command: {hook_cmd})\n")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="ag-sidekick",
        description="Zero-idle-token local context capsule & side-channel explainer for Antigravity.",
    )
    parser.add_argument("-V", "--version", action="version", version=f"%(prog)s {__version__}")
    sub = parser.add_subparsers(dest="subcommand", required=True)

    # Phase 1: hook
    p_hook = sub.add_parser("hook", help="Antigravity PreToolUse/Stop lifecycle hook handler (stdin->stdout JSON).")
    p_hook.set_defaults(func=_cmd_hook)

    # Phase 1: build
    p_build = sub.add_parser("build", help="Manually build/refresh ag_capsule.md locally (0 tokens).")
    p_build.add_argument("-w", "--workspace", default=".", help="Workspace directory (default: current dir).")
    p_build.add_argument("-t", "--transcript", default=None, help="Explicit Antigravity transcript.jsonl path.")
    p_build.add_argument("-q", "--question", default="", help="Explicit active question text.")
    p_build.add_argument("-f", "--file", action="append", help="Extra targeted file(s) to extract signatures from.")
    p_build.add_argument("--capsule", default=None, help="Override capsule output path.")
    p_build.add_argument("--max-words", type=int, default=None, help="Word ceiling (<2500).")
    p_build.set_defaults(func=_cmd_build)

    # Phase 1: watch
    p_watch = sub.add_parser("watch", help="Lightweight incremental transcript.jsonl watcher (CLI & Desktop).")
    p_watch.add_argument("-w", "--workspace", default=".", help="Workspace directory (default: current dir).")
    p_watch.add_argument("-t", "--transcript", default=None, help="Explicit transcript.jsonl to tail.")
    p_watch.add_argument("--interval", type=float, default=0.5, help="Poll interval in seconds (default: 0.5).")
    p_watch.add_argument("--once", action="store_true", help="Build once from latest transcript and exit.")
    p_watch.add_argument("--capsule", default=None, help="Override capsule output path.")
    p_watch.set_defaults(func=_cmd_watch)

    # Phase 1: wrap
    p_wrap = sub.add_parser("wrap", help="Transparent POSIX PTY wrapper around Antigravity CLI (`agy`).")
    p_wrap.add_argument("-w", "--workspace", default=".", help="Workspace directory.")
    p_wrap.add_argument("--capsule", default=None, help="Override capsule output path.")
    p_wrap.add_argument("command", nargs=argparse.REMAINDER, help="Command to wrap (default: agy).")
    p_wrap.set_defaults(func=_cmd_wrap)

    # Phase 2 Mode A: copy
    p_copy = sub.add_parser("copy", help="Mode A: Zero-quota clipboard handoff for Gemini Web.")
    p_copy.add_argument("--lang", choices=("vi", "en"), default=None, help="Explanation language (default: vi).")
    p_copy.add_argument("--refresh", action="store_true", help="Rebuild capsule locally before copying.")
    p_copy.add_argument("--stdout", action="store_true", help="Print prompt to stdout instead of clipboard.")
    p_copy.add_argument("--no-notify", action="store_true", help="Suppress desktop notification.")
    p_copy.add_argument("-w", "--workspace", default=None, help="Workspace dir if refreshing.")
    p_copy.add_argument("--capsule", default=None, help="Override capsule file path.")
    p_copy.set_defaults(func=_cmd_copy)

    # Phase 2 Mode B: ask
    p_ask = sub.add_parser("ask", help="Mode B: Instant read-only ephemeral TUI split/popup explainer.")
    p_ask.add_argument("question", nargs="*", help="Optional custom initial question.")
    p_ask.add_argument("--popup", action="store_true", help="Force launch in tmux popup or floating terminal.")
    p_ask.add_argument("--inline", action="store_true", help="Force run inline in the current terminal/split.")
    p_ask.add_argument("--model", default=None, help="Override fast LLM model (default: gemini-4-hydrogen-low for agy).")
    p_ask.add_argument("--deep-model", default=None, help="Override /deep Read-Only model (default: gemini-4-carbon-low).")
    p_ask.add_argument("--provider", choices=("auto", "agy", "gemini", "openai"), default=None, help="LLM backend.")
    p_ask.add_argument("--base-url", default=None, help="Custom API base URL (e.g. Ollama/OpenRouter).")
    p_ask.add_argument("--lang", choices=("vi", "en"), default=None, help="Explanation language (default: vi).")
    p_ask.add_argument("--refresh", action="store_true", help="Rebuild capsule locally before opening.")
    p_ask.add_argument("--auto", action="store_true", help="Auto-explain Active Question & A/B/C immediately on open.")
    p_ask.add_argument("--no-auto", action="store_true", help="Wait for user input first (default).")
    p_ask.add_argument("-w", "--workspace", default=None, help="Workspace dir for multi-tab capsule isolation.")
    p_ask.add_argument("--capsule", default=None, help="Override capsule file path.")
    p_ask.set_defaults(func=_cmd_ask)

    # Utility: status
    p_status = sub.add_parser("status", help="Inspect current capsule status, backends, and hooks.")
    p_status.add_argument("--json", action="store_true", help="Emit machine-readable JSON.")
    p_status.add_argument("-w", "--workspace", default=None, help="Inspect workspace-scoped capsule.")
    p_status.add_argument("--capsule", default=None, help="Override capsule file path.")
    p_status.set_defaults(func=_cmd_status)

    # Utility: install-hooks
    p_inst = sub.add_parser("install-hooks", help="Safely merge ag-sidekick into Antigravity hooks.json.")
    p_inst.add_argument("--global", dest="global_hooks", action="store_true", help="Install in ~/.gemini/config/hooks.json.")
    p_inst.add_argument("--project", default=".", help="Project root for .agents/hooks.json (default: .).")
    p_inst.add_argument("--command", default=None, help="Custom hook command override.")
    p_inst.add_argument("--uninstall", action="store_true", help="Remove ag-sidekick hook entry.")
    p_inst.set_defaults(func=_cmd_install_hooks)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    return int(args.func(args))


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
