#!/usr/bin/env sh
# Thin POSIX wrapper for Antigravity lifecycle hooks -> Phase 1 capsule builder.
set -eu

if command -v ag-sidekick-hook >/dev/null 2>&1; then
    exec ag-sidekick-hook
fi

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
exec python3 "$SCRIPT_DIR/capture.py"
