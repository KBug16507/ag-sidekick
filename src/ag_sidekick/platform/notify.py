"""Cross-platform desktop notification adapter (notify-send, osascript, Windows fallback)."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path


def detect_notify_backend() -> str | None:
    """Return available desktop notification backend."""
    if sys.platform == "darwin":
        return "osascript" if shutil.which("osascript") else None
    if sys.platform == "win32":
        # Lightweight no-dependency notifications are not implemented on Windows yet.
        return None
    return "notify-send" if shutil.which("notify-send") else None


def _escape_applescript(text: str) -> str:
    return text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", " ")


def send_notification(
    title: str,
    body: str,
    *,
    app_name: str = "ag-sidekick",
    urgency: str = "normal",
) -> bool:
    """Send a brief desktop notification. Never raises on failure."""
    backend = detect_notify_backend()
    if not backend:
        return False

    try:
        if backend == "notify-send":
            env = os.environ.copy()
            if not env.get("DBUS_SESSION_BUS_ADDRESS") and sys.platform != "win32" and hasattr(os, "getuid"):
                bus = Path(os.sep, "run", "user", str(os.getuid()), "bus")
                if bus.exists():
                    env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={bus}"
            proc = subprocess.run(
                [
                    "notify-send",
                    "-a",
                    app_name,
                    "-u",
                    urgency,
                    "-t",
                    "3500",
                    title,
                    body,
                ],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=2,
                check=False,
            )
            return proc.returncode == 0

        if backend == "osascript":
            script = (
                f'display notification "{_escape_applescript(body)}" '
                f'with title "{_escape_applescript(title)}"'
            )
            proc = subprocess.run(
                ["osascript", "-e", script],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=2,
                check=False,
            )
            return proc.returncode == 0

        if backend == "powershell":
            # Lightweight non-blocking fallback on Windows without extra packages.
            return False
    except Exception:
        return False

    return False
