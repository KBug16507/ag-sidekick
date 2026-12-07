# Changelog

All notable changes to `ag-sidekick` are documented in this file.

## [0.2.0] - 2026-12-07

### Added
- **Pure-Rust Rewrite (`crates/sidekick-core`, `crates/sidekick-cli`)**: Zero Python, zero Node.js, and zero C-compiler dependencies; standalone `ag-sidekick-hook` binary executes Phase 1 hooks in `<5ms`.
- **Full `ratatui` + `crossterm` Read-Only TUI**: Scrollable chat viewport with streaming markdown styling, centered interactive Model Picker modal (`m` / `/model`, `s` to save default), `/deep` Read-Only inspection, `/reload` forced worker reset, and instant `Esc`/`q` abort & cleanup.
- **Cross-Platform PTY Wrapper (`portable-pty`)**: `ag-sidekick wrap` now supports Windows ConPTY in addition to Linux and macOS PTYs.
- **Native Win32 Clipboard (`clipboard-win`)**: Sub-millisecond Unicode clipboard copy on Windows without spawning PowerShell.
- **English-First Localization + Full Bilingual i18n**: Default language is now `en` across CLI, TUI, prompts, notifications, plugin metadata, and README, while keeping full Vietnamese (`vi`) support via `--lang vi` or `AG_SIDEKICK_LANG=vi`.
- **Native Antigravity Plugin Bundle (`plugin/`)**: Includes `plugin.json`, `hooks.json`, and English `skills/ag-sidekick/SKILL.md`.
- **Cross-Platform CI & Release Workflows**: Automated GitHub Actions testing on Linux, Windows, and macOS plus release archives (`.zip` / `.tar.gz`) on `v*` tags.
- **Documentation Suite**: Redesigned `README.md` with rendered high-DPI screenshots, `PRIVACY.md`, `PROMPT_REBUILD_BY_AI.md`, and `CHANGELOG.md`.

### Removed
- Legacy Python implementation (`src/ag_sidekick`, `pyproject.toml`, `uv.lock`, `.agents/hooks/capture.py`).

## [0.1.0] - 2026-12-06

### Added
- Initial Python stdlib implementation of Phase 1 (hooks, transcript watcher, POSIX PTY wrapper, 4-block capsule builder, 2-layer redaction) and Phase 2 (Mode A clipboard handoff, Mode B `agy`/Gemini/OpenAI streaming TUI).
