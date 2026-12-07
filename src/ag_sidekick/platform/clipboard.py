"""Cross-platform clipboard adapter (Wayland wl-copy, X11 xclip/xsel, macOS pbcopy, Windows)."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys


def detect_clipboard_backend() -> str | None:
    """Return the preferred available clipboard backend for the current OS/display."""
    if sys.platform == "darwin":
        return "pbcopy" if shutil.which("pbcopy") else None

    if sys.platform == "win32":
        if shutil.which("powershell") or shutil.which("pwsh"):
            return "powershell"
        if shutil.which("clip"):
            return "clip"
        return None

    # Linux / BSD: prefer Wayland wl-copy when WAYLAND_DISPLAY is active, then X11 tools.
    if os.environ.get("WAYLAND_DISPLAY") and shutil.which("wl-copy"):
        return "wl-copy"
    if os.environ.get("DISPLAY"):
        if shutil.which("xclip"):
            return "xclip"
        if shutil.which("xsel"):
            return "xsel"
    if shutil.which("wl-copy"):
        return "wl-copy"
    if shutil.which("xclip"):
        return "xclip"
    if shutil.which("xsel"):
        return "xsel"
    return None


def copy_to_clipboard(text: str) -> tuple[bool, str]:
    """Copy UTF-8 text to the system clipboard.

    Returns (success, backend_name_or_error_message).
    """
    backend = detect_clipboard_backend()
    if not backend:
        return False, "No clipboard backend found (install wl-clipboard, xclip, or xsel)."

    cmd: list[str]
    encoded: bytes
    if backend == "wl-copy":
        cmd = ["wl-copy"]
        encoded = text.encode("utf-8")
    elif backend == "xclip":
        cmd = ["xclip", "-selection", "clipboard"]
        encoded = text.encode("utf-8")
    elif backend == "xsel":
        cmd = ["xsel", "--clipboard", "--input"]
        encoded = text.encode("utf-8")
    elif backend == "pbcopy":
        cmd = ["pbcopy"]
        encoded = text.encode("utf-8")
    elif backend == "powershell":
        ps_exe = shutil.which("pwsh") or shutil.which("powershell") or "powershell"
        cmd = [
            ps_exe,
            "-NoProfile",
            "-Command",
            "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; "
            "$raw = [Console]::In.ReadToEnd(); Set-Clipboard -Value $raw",
        ]
        encoded = text.encode("utf-8")
    elif backend == "clip":
        cmd = ["clip"]
        encoded = text.encode("utf-16le")
    else:
        return False, f"Unsupported clipboard backend: {backend}"

    try:
        # CRITICAL: Redirect stdout/stderr to DEVNULL (never capture_output=True)
        # because wl-copy and xclip fork background daemons that inherit pipe FDs.
        proc = subprocess.run(
            cmd,
            input=encoded,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=4,
            check=False,
        )
        if proc.returncode == 0:
            return True, backend
        return False, f"{backend} exited with code {proc.returncode}"
    except Exception as exc:
        return False, f"{backend} failed: {exc}"
