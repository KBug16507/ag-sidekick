# Privacy & Security Policy — `ag-sidekick`

`ag-sidekick` is designed to be **local-first, strictly read-only, and zero-telemetry**.

## 1. Zero Telemetry & Zero Background Network Calls
- `ag-sidekick` has **no analytics, no crash reporters, no update pings, and no embedded web server**.
- **Phase 1** (`ag-sidekick-hook`, `build`, `watch`, `wrap`) runs 100% locally on CPU and performs **zero network requests**.
- **Mode A** (`ag-sidekick copy`) operates 100% locally (reads capsule, applies a second secret-redaction pass, writes to your OS clipboard) and performs **zero network requests**.
- **Mode B** (`ag-sidekick ask`) only sends redacted context when you explicitly open it and submit a question, using whichever backend you chose (`agy` CLI, local Ollama via `AG_SIDEKICK_BASE_URL=http://localhost:11434/v1`, or your own Gemini/OpenAI API key).

## 2. Two-Layer Defense-in-Depth Secret Protection
1. **Sensitive File Blocklist (Never Read):** Files matching `.env`, `.env.*` (excluding `.example`/`.sample`/`.template`/`.dist`/`.schema`), `*.env`, `.envrc`, `.npmrc`, `.pypirc`, `.netrc`, `.htpasswd`, `.pgpass`, `.secrets`, SSH private keys (`id_rsa`, `id_ed25519`, `id_ecdsa`, `id_dsa`), `credentials.json`, `client_secret.json`, `service-account*.json`, `service_account*.json`, `secrets.*`, `master.key`, and keystores (`*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `*.kdbx`) are never read into the capsule.
2. **Idempotent Secret Redaction (2 Passes):** Before writing `ag_capsule.md` **and** again before copying to clipboard or sending to Mode B, `ag-sidekick` automatically redacts PEM private keys, Gemini/Anthropic/OpenAI/Stripe/GitHub/GitLab/Slack/AWS/HuggingFace tokens, JWTs, `Authorization` headers, Bearer tokens, URL passwords, and quoted/unquoted secret env assignments.
3. **Symlink Escape Guard:** Mentioned filenames resolved inside a workspace are canonicalized and verified to stay within the workspace root.

## 3. Strictly Read-Only & Ephemeral Guarantees
- Mode B never writes to your workspace files, Antigravity transcripts, or `brain/` directory.
- When using the `agy` backend, `ag-sidekick` passes strict `--settings` deny policies (`write_file(*)`, `command(*)`, `execute_url(*)`, `download_url(*)`, `mcp(*)`, plus `read_file(*)` in fast mode) and sets `AG_SIDEKICK_INTERNAL=1` so child hooks never overwrite your capsule.
- All side-channel conversation history lives strictly in RAM and is wiped on `Esc`/`q`, and any temporary `agy` side-channel conversation is automatically cleaned up via `agy conversations clean --yes`.

## 4. Local Files Written on Disk
- Runtime capsules: `$XDG_RUNTIME_DIR/ag_capsule_<hash>.md`, `$XDG_RUNTIME_DIR/ag_capsule.md`, and companion `*.meta.json` (or OS temp dir on Windows).
- Optional user config (only when you run `/model save`): `~/.config/ag-sidekick/config.toml` (Linux/macOS) or `%APPDATA%\ag-sidekick\config.toml` (Windows).
- Hook registration (only when you run `ag-sidekick install-hooks`): merges `ag-sidekick-capsule` into `~/.gemini/config/hooks.json` or `.agents/hooks.json` without overwriting other hooks.
