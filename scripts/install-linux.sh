#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"

cd "$REPO_ROOT"
echo "[ag-sidekick] Building Pure-Rust release binaries..."
cargo build --release --workspace

mkdir -p "$REPO_ROOT/plugin/bin" "$HOME/.local/bin"
cp "$REPO_ROOT/target/release/ag-sidekick" "$REPO_ROOT/plugin/bin/ag-sidekick"
cp "$REPO_ROOT/target/release/ag-sidekick-hook" "$REPO_ROOT/plugin/bin/ag-sidekick-hook"
chmod +x "$REPO_ROOT/plugin/bin/ag-sidekick" "$REPO_ROOT/plugin/bin/ag-sidekick-hook"

ln -sf "$REPO_ROOT/plugin/bin/ag-sidekick" "$HOME/.local/bin/ag-sidekick"
ln -sf "$REPO_ROOT/plugin/bin/ag-sidekick-hook" "$HOME/.local/bin/ag-sidekick-hook"

echo "[ag-sidekick] Installed binaries to ~/.local/bin and plugin/bin"
"$HOME/.local/bin/ag-sidekick" install-hooks --global
"$HOME/.local/bin/ag-sidekick" status
