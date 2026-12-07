"""Module entrypoint for `python -m ag_sidekick`."""

from __future__ import annotations

import sys

from ag_sidekick.cli import main

if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
