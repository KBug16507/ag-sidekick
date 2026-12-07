> **Built with AI agents to stop AI agents from wasting your tokens** — 100% AI-assisted, tested on real Linux (Wayland / Kitty) & Windows setups, with zero hidden magic: I shipped the full [rebuild prompt](./PROMPT_REBUILD_BY_AI.md) right in the repo so you can spin up or mod your own edition. Drop a ⭐ Star if it saves your context window and wallet!

<div align="center">

# ag-sidekick

**Zero-idle-token local context capsule & strictly read-only side-channel explainer for Antigravity CLI, Desktop, and IDE.**

*Local-First Pure-Rust Runtime for **Windows 11 / 10**, **Linux (Wayland / X11)**, and **macOS** — zero Python, zero Node.js, zero telemetry, zero main-agent context pollution. Costs **0 tokens** when you understand the question yourself; invokes an ephemeral Read-Only explainer only when you press your shortcut.*

[![GitHub Stars](https://img.shields.io/github/stars/KBug16507/ag-sidekick?style=for-the-badge&logo=github&color=E5B33A)](https://github.com/KBug16507/ag-sidekick)
[![Download Windows](https://img.shields.io/badge/Download-Windows%20(.zip)-1F8260?style=for-the-badge&logo=windows)](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-windows-x86_64.zip)
[![Download Linux](https://img.shields.io/badge/Download-Linux%20(.tar.gz)-256FA8?style=for-the-badge&logo=linux)](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-linux-x86_64.tar.gz)
[![Download macOS](https://img.shields.io/badge/Download-macOS%20(.tar.gz)-4B5563?style=for-the-badge&logo=apple)](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-macos-aarch64.tar.gz)
[![License: MIT](https://img.shields.io/badge/License-MIT-241C14?style=for-the-badge)](./LICENSE)

</div>

<p align="center">
  <img src="docs/screenshots/hero-showcase.png" alt="ag-sidekick Kitty horizontal split showing Antigravity CLI paused on ask_question above and the Pure-Rust ratatui Read-Only explainer below" width="100%" />
</p>

---

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <strong>Mode B · <code>/deep</code> Read-Only Repo Inspection</strong><br/><br/>
      <img src="docs/screenshots/mode-b-deep-readonly.png" alt="ag-sidekick /deep Read-Only mode inspecting files with write/command/MCP hard-blocked" width="100%" />
    </td>
    <td width="50%" align="center">
      <strong>Interactive <code>ratatui</code> Model Picker Modal</strong><br/><br/>
      <img src="docs/screenshots/mode-b-model-picker.png" alt="ag-sidekick interactive Model Picker modal fetching live agy models" width="100%" />
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <strong>Mode A · Zero-Quota Clipboard Handoff (0 Tokens)</strong><br/><br/>
      <img src="docs/screenshots/mode-a-clipboard.png" alt="ag-sidekick Mode A zero-quota clipboard handoff with desktop notification and 3-part prompt" width="100%" />
    </td>
    <td width="50%" align="center">
      <strong>Capsule Health, &lt;5ms Hook &amp; Redaction Status</strong><br/><br/>
      <img src="docs/screenshots/status-capsule-overview.png" alt="ag-sidekick status showing Pure-Rust 3.1ms hook build time, word budget, and backends" width="100%" />
    </td>
  </tr>
</table>

---

## Quick Start

> **Pure-Rust Native Runtime** — **zero Python**, **zero Node.js**, and **zero external runtime dependencies**!  
> Works seamlessly with **Antigravity CLI (`agy`)**, **Antigravity Desktop**, and **Antigravity IDE** via native lifecycle hooks (`PreToolUse` + `Stop`), incremental `transcript.jsonl` watching, or cross-platform PTY wrapping (`portable-pty` / Windows ConPTY).

### Key Highlights
- **Zero-Token Idle Overhead (`<5ms` Phase 1 Hook)**: Whenever Antigravity pauses at `ask_question` (A/B/C) or finishes a turn, `ag-sidekick-hook` extracts a compact **`<2,500`-word Context Capsule** 100% locally on CPU (active question, recent 3–5 tool trail, `git status/diff` + structural code signatures without function bodies, and `graphify-out/` / `ARCHITECTURE.md` hooks). If you already understand the choice, you spend **0 tokens**.
- **Dual-Mode On-Demand Explainer (Phase 2)**:
  - **Mode A (`ag-sidekick copy`) — 0 Coding Tokens**: Wraps the capsule in a grounded 3-part *Software Architecture Interpreter* prompt and copies it straight to your clipboard (`wl-copy` / `xclip` / `xsel` / `pbcopy` / native Win32) so you can paste into Gemini Web.
  - **Mode B (`ag-sidekick ask`) — Ephemeral `ratatui` Read-Only TUI**: Opens an instant split or floating popup powered directly by your signed-in **`agy`** (`gemini-4-hydrogen-low` — zero external API key required), Gemini REST, or any OpenAI-compatible/Ollama endpoint.
- **Strictly Read-Only & Zero-Trace**: Mode B keeps chat history strictly in RAM, blocks all file edits/commands/MCP via `agy --settings`, writes **0 lines** to your main agent conversation, and automatically deletes its temporary side-channel conversation on `Esc` or `q`.
- **2-Layer Secret Redaction (Defense-in-Depth)**: Sensitive files (`.env`, `.env.*`, `*.env`, `.envrc`, `*.pem`, `*.key`, `credentials.json`, `service-account*.json`, `secrets.*`, `.npmrc`, `.netrc`) are never read, and API keys/JWTs/PEMs/URL passwords/quoted secrets are automatically redacted both before writing the capsule and again before clipboard/LLM output.
- **Multi-Tab Workspace Isolation & Bilingual (`en` default / `vi`)**: Deterministic per-workspace capsules (`ag_capsule_<hash>.md`) keep parallel project tabs isolated while maintaining a global latest capsule for OS-wide hotkeys. English is the default across CLI, TUI, prompts, and plugin metadata; switch to Vietnamese anytime with `--lang vi` or `AG_SIDEKICK_LANG=vi`.

### Windows 11 / 10

1. Download [**`ag-sidekick-windows-x86_64.zip`**](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-windows-x86_64.zip) from [**GitHub Releases**](https://github.com/KBug16507/ag-sidekick/releases/latest) and extract `ag-sidekick.exe` + `ag-sidekick-hook.exe` to a folder on your `PATH`.
2. Enable global Antigravity hooks and verify:

```powershell
ag-sidekick install-hooks --global
ag-sidekick status
```

*(Or build from source on Windows with [Rust](https://rustup.rs/)):*

```powershell
git clone https://github.com/KBug16507/ag-sidekick.git
cd ag-sidekick
.\scripts\install-windows.ps1
```

### Linux (Wayland / Hyprland / X11)

1. Download [**`ag-sidekick-linux-x86_64.tar.gz`**](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-linux-x86_64.tar.gz), extract into `~/.local/bin`, and run `ag-sidekick install-hooks --global`.
2. *(Or build from source with Rust):*

```bash
git clone https://github.com/KBug16507/ag-sidekick.git
cd ag-sidekick
./scripts/install-linux.sh
```

### macOS (Apple Silicon)

Download [**`ag-sidekick-macos-aarch64.tar.gz`**](https://github.com/KBug16507/ag-sidekick/releases/latest/download/ag-sidekick-macos-aarch64.tar.gz) from [**GitHub Releases**](https://github.com/KBug16507/ag-sidekick/releases/latest), extract into `/usr/local/bin` or `~/.local/bin`, and run `ag-sidekick install-hooks --global`.

### Antigravity Native Plugin Bundle

This repo ships a native Antigravity Plugin under [`plugin/`](./plugin/) (`plugin.json`, `hooks.json`, and `skills/ag-sidekick/SKILL.md`). You can copy or link `plugin/` into `~/.gemini/config/plugins/ag-sidekick` (or install via `agy plugin install`) so Antigravity automatically registers both the lifecycle hooks and the `ag-sidekick` skill.

### One-Touch Keybindings (Work Even While Paused on `ask_question`)

#### Option A — Kitty Horizontal Split (Same Tab — Recommended)
Add to `~/.config/kitty/kitty.conf`:
```conf
enabled_layouts splits:split_axis=horizontal,stack
map alt+/ launch --type=window --location=hsplit --bias=45 --cwd=current --title="ag-sidekick (Read-Only)" ag-sidekick ask --inline --workspace .
```

#### Option B — `tmux` Popup (`~/.tmux.conf`)
```tmux
# Prefix + ?  -> Mode B Read-Only TUI Popup (Esc or q to close & wipe RAM)
bind-key ? display-popup -E -w 86% -h 82% -T " ag-sidekick (Read-Only) " "env AG_SIDEKICK_IN_POPUP=1 ag-sidekick ask --inline"

# Prefix + y  -> Mode A Zero-Quota Clipboard Handoff (0 tokens)
bind-key y run-shell "ag-sidekick copy"
```

#### Option C — Hyprland (`~/.config/hypr/hyprland.conf`)
```ini
windowrulev2 = float, class:^(ag-sidekick-popup)$
windowrulev2 = center, class:^(ag-sidekick-popup)$
windowrulev2 = size 960 680, class:^(ag-sidekick-popup)$

bind = SUPER SHIFT, C, exec, ag-sidekick copy
bind = SUPER SHIFT, E, exec, ag-sidekick ask --popup
```

#### Option D — Windows Terminal / GNOME / KDE Shortcuts
- **Mode A (0-token Copy):** bind a shortcut to `ag-sidekick copy`
- **Mode B (Floating Explainer):** bind a shortcut to `ag-sidekick ask --popup`

### Quick Controls (Inside Mode B `ratatui` TUI)

- **Empty `Enter`** — Translate the active question & compare all A/B/C options grounded in your repo.
- **Type any question + `Enter`** — Multi-turn follow-up on the same capsule.
- **`/deep <question>`** — Switch to Read-Only deep inspection (`read_file(*)` allowed; writes, shell commands & MCP hard-denied).
- **`m`** (or `/model`, `/model save`) — Open the interactive Model Picker modal (`↑`/`↓`, `Enter` to use, `s` to save default to `config.toml`).
- **`c`** / **`/copy`** — Copy capsule + interpreter prompt to clipboard (0 tokens).
- **`r`** / **`/reload`** — Refresh capsule from disk/git/transcript and reset the worker.
- **`Esc`** or **`q`** — Close immediately, wipe RAM, and clean temporary `agy` conversations.

### Configuration (Environment Variables & `config.toml`)

Optional persistent config lives at `~/.config/ag-sidekick/config.toml` (Linux/macOS) or `%APPDATA%\ag-sidekick\config.toml` (Windows). Precedence: **CLI flags > Env vars > `config.toml` > Defaults**.

| Environment Variable | Default | Description |
| :--- | :--- | :--- |
| `AG_SIDEKICK_LANG` | `en` | UI & explanation language (`en` or `vi`). |
| `AG_SIDEKICK_PROVIDER` | `auto` | `auto` (prefers local `agy` if no external key is set), `agy`, `gemini`, or `openai` (Ollama / OpenRouter / Groq / vLLM). |
| `AG_SIDEKICK_AGY_MODEL` | `gemini-4-hydrogen-low` | Fast default model when using the `agy` backend (zero external API keys). |
| `AG_SIDEKICK_DEEP_MODEL` | `gemini-4-carbon-low` | Read-Only `/deep` model on the `agy` backend. |
| `GEMINI_API_KEY` / `AG_SIDEKICK_API_KEY` | _(empty)_ | Optional external API key for Mode B HTTP streaming (not needed for `agy` backend or Mode A). |
| `AG_SIDEKICK_MODEL` | _(by provider)_ | Force a specific model ID for Mode B. |
| `AG_SIDEKICK_BASE_URL` | _(by provider)_ | Custom OpenAI-compatible endpoint (e.g. `http://localhost:11434/v1` for Ollama). |
| `AG_SIDEKICK_CAPSULE` | `$XDG_RUNTIME_DIR/ag_capsule.md` | Custom capsule file path override. |
| `AG_SIDEKICK_TERMINAL` | _(auto-detect)_ | Custom terminal emulator command for `--popup`. |

---

## Outbound Network Requests

`ag-sidekick` is **local-first**: Phase 1 (`hook`, `build`, `watch`, `wrap`) and Mode A (`copy`) make **zero network requests** (**zero telemetry, zero analytics, zero web server**). Outbound traffic only occurs when you explicitly invoke Mode B (`ag-sidekick ask`):

| Endpoint / Action | Purpose | When It Runs | How to Disable |
| :--- | :--- | :--- | :--- |
| Local `agy --input-format stream-json` *(default Mode B backend)* | Stream Read-Only explanations using your signed-in Antigravity CLI | **Manual only** — only when you open `ag-sidekick ask` and submit a prompt | Use Mode A (`ag-sidekick copy`, 0 network requests) or point `AG_SIDEKICK_BASE_URL` to local Ollama |
| `generativelanguage.googleapis.com/v1beta` *(optional Gemini REST)* | Stream Mode B answers if `GEMINI_API_KEY` / `--provider gemini` is set | **Manual only** — on Mode B turns when Gemini REST provider is active | Unset `GEMINI_API_KEY` or use `agy` / Ollama / Mode A |
| Custom `AG_SIDEKICK_BASE_URL` *(e.g. `localhost:11434/v1`)* | Stream Mode B answers via local Ollama or OpenAI-compatible endpoint | **Manual only** — when `--provider openai` or `AG_SIDEKICK_BASE_URL` is configured | Point to `http://localhost:11434/v1` for 100% offline local LLM inference |
| Local `agy models` / `agy conversations clean --yes` | Populate Model Picker & delete ephemeral side-channel sessions | Only when opening Model Picker (`m`) or exiting Mode B (`agy` backend) | Not called in Mode A or HTTP providers |

See [`PRIVACY.md`](./PRIVACY.md) for full security, redaction, and OS permission details.

---

## ⭐ Support This Project

If **ag-sidekick** saves you tokens and keeps your main AI coding sessions clean, please consider giving this repository a **⭐ Star** on GitHub — it really helps!

<p align="center">
  <a href="https://github.com/KBug16507/ag-sidekick">
    <img src="https://img.shields.io/badge/%E2%AD%90%20Star%20ag--sidekick%20on%20GitHub-E5B33A?style=for-the-badge&logo=github&logoColor=241C14" alt="Star ag-sidekick on GitHub" />
  </a>
</p>

- **Rebuild your own edition with AI:** [`PROMPT_REBUILD_BY_AI.md`](./PROMPT_REBUILD_BY_AI.md)
- **Changelog, Privacy & License:** [`CHANGELOG.md`](./CHANGELOG.md) · [`PRIVACY.md`](./PRIVACY.md) · [`LICENSE`](./LICENSE)
