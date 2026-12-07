# Prompt to Rebuild `ag-sidekick` with AI

Copy this specification into your favorite AI coding agent (Antigravity, Claude Code, Codex, Cursor) to build your own Pure-Rust edition of **`ag-sidekick`** from scratch.

---

```text
Build `ag-sidekick`, a Pure-Rust, zero-idle-token local context capsule builder and
strictly read-only side-channel architecture explainer for Antigravity CLI (`agy`),
Desktop, and IDE, packaged as both a cross-platform CLI (Linux, macOS, Windows) and a
native Antigravity Plugin (`plugin/`).

## Core Problem Solved ("Side-Channel Context Loss")
When an AI coding agent pauses to ask a technical A/B/C decision (`ask_question`), users
want an instant, repo-grounded explanation of what the question means and the concrete
trade-offs of each option — WITHOUT spending tokens when they already understand the
question, and WITHOUT polluting the main agent's conversation context.

## Architecture (2 Independent Phases)

### Phase 1: Local Context Capsule Builder (Pure CPU · 0 LLM Tokens · <5ms)
- Dedicated ultra-fast binary `ag-sidekick-hook` (and `ag-sidekick hook`) implementing
  Antigravity's `hooks.json` stdin->stdout JSON contract for `PreToolUse`
  (`ask_question|ask_user|request_user_input` -> `{"decision":"allow"}`) and `Stop`
  (`{"decision":"stop"}`), fail-open on errors, skipping subagents (`<swarm_worker>`,
  `<SUBAGENT_TASK>`), `USER_CANCELED`, `fullyIdle: false`, and `AG_SIDEKICK_INTERNAL=1`.
- Incremental `transcript.jsonl` watcher (`ag-sidekick watch`) with partial-line-safe
  newline cursoring.
- Cross-platform transparent PTY wrapper (`ag-sidekick wrap`) using `portable-pty`
  (Linux/macOS PTY + Windows ConPTY).
- 4-Block `<2,500`-word Context Capsule written atomically via temp file + rename:
  1. Active Question & Options (verbatim A/B/C labels + multi-select tag)
  2. Recent Agent Trail (last user goal + 3-5 recent tool calls incl. `AbsolutePath`/`Path`/`CommandLine` + exit codes)
  3. Targeted Code Context (`git status -s` preserving leading spaces, `git diff --stat`,
     and Pure-Rust structural signature extraction for Python/TS/JS/Go/Rust/config without
     function bodies, with symlink-escape protection)
  4. Architecture Graph Hook (auto-detect `graphify-out/graph.json` links/edges,
     `GRAPH_REPORT.md`, or `ARCHITECTURE.md`)
- Workspace-scoped multi-tab isolation (`ag_capsule_<sha1[:10]>.md`) + global latest
  `ag_capsule.md` dual-write when no explicit capsule override is set.
- 2-Layer idempotent secret redaction (PEM, Gemini, Anthropic, OpenAI, Stripe, GitHub,
  GitLab, Slack, AWS, HF, JWT, Bearer/Basic Auth, URL passwords, quoted/unquoted env
  secrets while preserving placeholders) + sensitive file blocklist (`.env`, `.env.*`,
  `*.env`, `.envrc`, `*.pem`, `*.key`, `credentials.json`, `service-account*.json`, etc.).

### Phase 2: On-Demand Dual-Mode Explainer (Only Runs When Triggered)
- Mode A (`ag-sidekick copy`): Wraps capsule in a 3-section "Software Architecture
  Interpreter" prompt (1. Plain-Language Translation, 2. Option-by-Option Trade-offs,
  3. Safest Recommendation), runs a 2nd redaction pass, copies to OS clipboard
  (Linux `wl-copy`/`xclip`/`xsel` with DEVNULL stdio, macOS `pbcopy`, Windows native
  `clipboard-win`), and sends desktop notification (`notify-send` / `osascript`).
- Mode B (`ag-sidekick ask`): Full `ratatui` + `crossterm` ephemeral Read-Only TUI
  (plus non-TTY piped fallback) supporting:
  - Default `agy` backend (`agy --input-format stream-json --output-format stream-json`)
    pre-warmed in background with strict Read-Only `--settings` permissions, continuous
    stderr drain, immediate `init` conversation ID capture, abort-safe stream reset,
    and detached zero-trace `agy conversations clean --yes <ids...>` on exit.
  - Optional HTTP SSE streaming via `ureq` (`rustls`, zero OpenSSL) for Gemini REST and
    OpenAI-compatible / Ollama endpoints.
  - Wait-first UX: empty `Enter` explains A/B/C; type any follow-up; `/deep <q>` enables
    Read-Only file inspection; `m` opens a centered interactive Model Picker modal with
    `s` to save default to `config.toml` (inserting before `[table]` sections); `c` copies;
    `r` reloads capsule & force-resets worker; `Esc`/`q` wipes RAM and exits.
  - Popup launcher (`tmux display-popup`, `kitty`, `foot`, `alacritty`, `ghostty`,
    `wezterm`, `wt.exe`, `cmd`, `osascript`).

### Localization, Plugin Packaging & CI
- English-first (`en` default) across CLI, TUI, prompts, plugin manifest, skill, and
  README, with full Vietnamese (`vi`) support via `--lang vi` / `AG_SIDEKICK_LANG=vi`.
- Native Antigravity Plugin under `plugin/` (`plugin.json`, `hooks.json`,
  `skills/ag-sidekick/SKILL.md`).
- Cargo workspace (`crates/sidekick-core`, `crates/sidekick-cli`), comprehensive unit +
  CLI integration tests (constructing dummy secret tokens dynamically at runtime so
  GitHub Push Protection never false-positives), and GitHub Actions CI + Release
  workflows for Windows, Linux, and macOS.
```
