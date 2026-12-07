---
name: ag-sidekick
description: >-
  Zero-idle-token local context capsule and strictly read-only side-channel explainer
  for Antigravity CLI (`agy`), Desktop, and IDE. Use when the user asks to configure,
  inspect, trigger, or troubleshoot `ag-sidekick` (Mode A zero-quota clipboard handoff,
  Mode B read-only `ratatui` TUI with `/deep` and Model Picker, hooks, or shortcuts).
---

# AG Sidekick — Zero-Idle-Token Side-Channel Explainer

`ag-sidekick` solves **Side-Channel Context Loss**: whenever Antigravity pauses on an
`ask_question` A/B/C decision or finishes a turn, Phase 1 (`ag-sidekick-hook`, Pure Rust,
`<5ms`, **0 tokens**) captures a redacted `<2,500`-word Context Capsule locally. Only when
the user explicitly invokes Phase 2 does it explain options in a strictly **Read-Only**
side-channel — writing **0 lines** back into the main agent's conversation.

## Core Commands

| Command | Mode / Purpose |
| :--- | :--- |
| `ag-sidekick status [--json] [-w DIR]` | Inspect capsule freshness, word budget (`<2500w`), redactions, backends, and hook status. |
| `ag-sidekick copy [--lang en\|vi] [--refresh] [--stdout]` | **Mode A (0 tokens):** Wrap capsule in the 3-part Software Architecture Interpreter prompt, redact again, and copy to clipboard for Gemini Web. |
| `ag-sidekick ask [--inline\|--popup] [--model M] [--lang en\|vi] [-w DIR]` | **Mode B (Read-Only TUI):** Open an ephemeral `ratatui` split/popup using `agy` directly (no external API key), Gemini REST, or OpenAI-compatible/Ollama. |
| `ag-sidekick build [-w DIR] [-q TEXT] [-f FILE]` | Manually rebuild the local context capsule (0 tokens). |
| `ag-sidekick watch [-w DIR] [--interval 0.5]` | Incrementally tail `transcript.jsonl` (alternative to lifecycle hooks). |
| `ag-sidekick wrap [-w DIR] -- agy` | Cross-platform PTY wrapper (Linux/macOS PTY & Windows ConPTY). |
| `ag-sidekick install-hooks --global` | Safely merge `ag-sidekick-capsule` into `~/.gemini/config/hooks.json` without overwriting existing hooks. |

## Interactive Controls in Mode B (`ag-sidekick ask`)

- **Empty `Enter`**: Translate the active question & compare all A/B/C options grounded in real code signatures.
- **`/deep <question>`**: Switch to Read-Only deep inspection (`read_file(*)` allowed; writes, commands, and MCP hard-denied).
- **`m`** or **`/model`** / **`/model save`**: Open the interactive Model Picker modal or persist default model to `config.toml`.
- **`c`** or **`/copy`**: Copy the current capsule + interpreter prompt to clipboard (0 tokens).
- **`r`** or **`/reload`**: Refresh the capsule from disk/git/transcript and reset the side-channel worker.
- **`Esc`** or **`q`**: Close immediately, wipe all in-memory turns, and delete temporary `agy` side-channel conversations.

## Language & Configuration

- Default language is **English (`en`)**; switch to Vietnamese anytime via `--lang vi` or `AG_SIDEKICK_LANG=vi` (or `lang = "vi"` in `~/.config/ag-sidekick/config.toml` / `%APPDATA%\ag-sidekick\config.toml`).
- Multi-tab isolation: pass `-w .` (e.g., Kitty horizontal split `Alt + /`) so each workspace uses its own deterministic capsule file while hooks also maintain the global latest `ag_capsule.md`.
