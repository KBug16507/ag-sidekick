#!/usr/bin/env python3
"""Fast (<50ms) cross-platform Antigravity hook bootstrapper for ag-sidekick."""

from __future__ import annotations

import json
import sys
from pathlib import Path

# Allow running directly from a cloned repo without requiring global install.
_REPO_SRC = Path(__file__).resolve().parents[2] / "src"
if _REPO_SRC.is_dir() and str(_REPO_SRC) not in sys.path:
    sys.path.insert(0, str(_REPO_SRC))

try:
    from ag_sidekick.capture.hook_handler import main
except Exception:
    # Fail-open if package is unavailable so Antigravity is never blocked.
    sys.stdout.write(json.dumps({"decision": "allow"}) + "\n")
    sys.stdout.flush()
    raise SystemExit(0)

if __name__ == "__main__":
    raise SystemExit(main())
