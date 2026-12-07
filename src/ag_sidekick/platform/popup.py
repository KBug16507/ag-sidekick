"""Cross-platform popup window / tmux display-popup launcher for Mode B."""

from __future__ import annotations

import os
import shlex
import shutil
import subprocess
import sys

LINUX_TERMINALS = (
    "kitty",
    "foot",
    "alacritty",
    "ghostty",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "xterm",
)


def detect_popup_backend(terminal_override: str = "") -> str:
    """Detect the best available popup backend: tmux, terminal emulator, or inline."""
    if os.environ.get("TMUX") and shutil.which("tmux"):
        return "tmux"

    override = (terminal_override or os.environ.get("AG_SIDEKICK_TERMINAL", "")).strip()
    if override:
        return f"custom:{override}"

    if sys.platform == "darwin":
        return "osascript" if shutil.which("osascript") else "inline"

    if sys.platform == "win32":
        if shutil.which("wt.exe") or shutil.which("wt"):
            return "wt"
        return "cmd"

    if os.environ.get("WAYLAND_DISPLAY") or os.environ.get("DISPLAY"):
        for term in LINUX_TERMINALS:
            if shutil.which(term):
                return term

    return "inline"


def _build_terminal_argv(backend: str, command: list[str], title: str) -> list[str]:
    if backend.startswith("custom:"):
        custom_parts = shlex.split(backend.split(":", 1)[1], posix=sys.platform != "win32")
        return [*custom_parts, *command]

    if backend == "kitty":
        return [
            "kitty",
            "--class",
            "ag-sidekick-popup",
            "--title",
            title,
            "-o",
            "initial_window_width=100c",
            "-o",
            "initial_window_height=34c",
            "--",
            *command,
        ]
    if backend == "foot":
        return [
            "foot",
            "--app-id",
            "ag-sidekick-popup",
            "--title",
            title,
            "-W",
            "100x34",
            "--",
            *command,
        ]
    if backend == "alacritty":
        return [
            "alacritty",
            "--class",
            "ag-sidekick-popup",
            "--title",
            title,
            "-e",
            *command,
        ]
    if backend == "ghostty":
        return [
            "ghostty",
            f"--title={title}",
            "-e",
            *command,
        ]
    if backend == "wezterm":
        return [
            "wezterm",
            "start",
            "--class",
            "ag-sidekick-popup",
            "--",
            *command,
        ]
    if backend == "gnome-terminal":
        return ["gnome-terminal", "--title", title, "--", *command]
    if backend == "konsole":
        return ["konsole", "--title", title, "-e", *command]
    if backend == "xterm":
        return ["xterm", "-T", title, "-geometry", "100x34", "-e", *command]
    if backend == "wt":
        return ["wt.exe", "new-tab", "--title", title, "--", *command]
    if backend == "cmd":
        safe_title = title if " " in title else f"{title} "
        return ["cmd", "/c", "start", safe_title, *command]
    return command


def launch_popup(
    command: list[str],
    *,
    title: str = "ag-sidekick (Read-Only)",
    env_extra: dict[str, str] | None = None,
    terminal_override: str = "",
) -> tuple[bool, str]:
    """Launch `command` inside a tmux popup or dedicated floating terminal window."""
    backend = detect_popup_backend(terminal_override)
    if backend == "inline":
        return False, "inline"

    env = os.environ.copy()
    env["AG_SIDEKICK_IN_POPUP"] = "1"
    if env_extra:
        env.update(env_extra)

    if backend == "tmux":
        inner = "env AG_SIDEKICK_IN_POPUP=1 " + " ".join(shlex.quote(arg) for arg in command)
        tmux_cmd = [
            "tmux",
            "display-popup",
            "-E",
            "-w",
            "86%",
            "-h",
            "82%",
            "-T",
            f" {title} ",
            inner,
        ]
        try:
            proc = subprocess.run(tmux_cmd, env=env, check=False)
            return proc.returncode == 0, "tmux"
        except Exception as exc:
            return False, f"tmux popup failed: {exc}"

    if backend == "osascript":
        shell_cmd = "env AG_SIDEKICK_IN_POPUP=1 " + " ".join(shlex.quote(arg) for arg in command)
        escaped = shell_cmd.replace("\\", "\\\\").replace('"', '\\"')
        script = f'tell application "Terminal" to do script "{escaped}"'
        try:
            proc = subprocess.run(
                ["osascript", "-e", script],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=False,
            )
            return proc.returncode == 0, "osascript"
        except Exception as exc:
            return False, f"osascript failed: {exc}"

    argv = _build_terminal_argv(backend, command, title)
    try:
        popen_kwargs: dict[str, object] = {
            "env": env,
            "stdin": subprocess.DEVNULL,
            "stdout": subprocess.DEVNULL,
            "stderr": subprocess.DEVNULL,
        }
        if sys.platform != "win32":
            popen_kwargs["start_new_session"] = True
        subprocess.Popen(argv, **popen_kwargs)  # type: ignore[arg-type]
        return True, backend
    except Exception as exc:
        return False, f"{backend} launch failed: {exc}"
