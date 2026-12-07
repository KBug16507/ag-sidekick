"""Tests for git context and AST/regex structural signature extraction."""

from __future__ import annotations

import subprocess
from pathlib import Path

from ag_sidekick.capsule.code_context import (
    build_targeted_code_context,
    extract_file_signatures,
    extract_mentioned_files,
    get_git_summary,
)


def test_python_ast_signatures_omit_body(tmp_path: Path) -> None:
    py_file = tmp_path / "auth.py"
    py_file.write_text(
        '''"""Auth module."""

class AuthService(BaseService):
    """Handles JWT verification."""

    timeout: int = 30

    async def verify_token(self, token: str, *, strict: bool = True) -> dict[str, str]:
        """Validate bearer token."""
        secret_impl_detail = "SHOULD_NOT_APPEAR_IN_SIGNATURES"
        return {"ok": secret_impl_detail}

def create_router(prefix: str = "/api") -> object:
    return None
''',
        encoding="utf-8",
    )

    sigs = extract_file_signatures(py_file)
    joined = "\n".join(sigs)
    assert "class AuthService(BaseService):" in joined
    assert "async def verify_token(self, token: str, *, strict: bool=True) -> dict[str, str]:" in joined
    assert "def create_router(prefix: str='/api') -> object:" in joined
    assert "SHOULD_NOT_APPEAR_IN_SIGNATURES" not in joined


def test_python_syntax_error_fallback(tmp_path: Path) -> None:
    broken = tmp_path / "wip.py"
    broken.write_text("class Broken:\n    def partial(self, x:\n", encoding="utf-8")
    sigs = extract_file_signatures(broken)
    assert any("class Broken:" in s for s in sigs)
    assert any("def partial(" in s for s in sigs)


def test_ts_go_rust_signatures(tmp_path: Path) -> None:
    ts_file = tmp_path / "client.ts"
    ts_file.write_text(
        "export interface SessionConfig {\n  ttl: number;\n}\n"
        "export async function refreshSession(id: string): Promise<void> {\n  const hidden = 1;\n}\n",
        encoding="utf-8",
    )
    go_file = tmp_path / "server.go"
    go_file.write_text(
        "package server\n\ntype Handler struct {\n  port int\n}\nfunc (h *Handler) Serve() error {\n  return nil\n}\n",
        encoding="utf-8",
    )
    rs_file = tmp_path / "lib.rs"
    rs_file.write_text(
        "pub struct Engine {\n  x: usize,\n}\npub async fn run_loop() -> Result<(), String> {\n  Ok(())\n}\n",
        encoding="utf-8",
    )

    ts_sigs = "\n".join(extract_file_signatures(ts_file))
    assert "export interface SessionConfig" in ts_sigs
    assert "export async function refreshSession" in ts_sigs
    assert "hidden" not in ts_sigs

    go_sigs = "\n".join(extract_file_signatures(go_file))
    assert "type Handler struct" in go_sigs
    assert "func (h *Handler) Serve() error" in go_sigs

    rs_sigs = "\n".join(extract_file_signatures(rs_file))
    assert "pub struct Engine" in rs_sigs
    assert "pub async fn run_loop()" in rs_sigs


def test_sensitive_file_is_skipped(tmp_path: Path) -> None:
    env_file = tmp_path / ".env"
    env_file.write_text("SECRET_KEY=topsecret123456\n", encoding="utf-8")
    sigs = extract_file_signatures(env_file)
    assert sigs == ["[SKIPPED: sensitive file]"]


def test_targeted_code_context_with_git(tmp_path: Path) -> None:
    subprocess.run(["git", "init"], cwd=tmp_path, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    (tmp_path / "src").mkdir()
    target = tmp_path / "src" / "payments.py"
    target.write_text("def charge(amount: int) -> bool:\n    return amount > 0\n", encoding="utf-8")
    env_file = tmp_path / ".env"
    fake_stripe = "_".join(("sk", "live", "1234567890abcdef12345678"))
    env_file.write_text(f"STRIPE_KEY={fake_stripe}\n", encoding="utf-8")

    md, files = build_targeted_code_context(
        tmp_path,
        question_text="Should we use idempotency keys in src/payments.py?",
        trail_files=[],
    )
    assert "src/payments.py" in files
    assert "def charge(amount: int) -> bool:" in md
    assert "Git Status" in md
    assert fake_stripe[:18] not in md


def test_git_summary_preserves_first_char_on_unstaged_modified_file(tmp_path: Path) -> None:
    subprocess.run(["git", "init"], cwd=tmp_path, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run(["git", "config", "user.email", "test@example.com"], cwd=tmp_path, check=True)
    subprocess.run(["git", "config", "user.name", "Test User"], cwd=tmp_path, check=True)
    (tmp_path / "src").mkdir()
    target = tmp_path / "src" / "payments.py"
    target.write_text("def charge() -> bool:\n    return True\n", encoding="utf-8")
    subprocess.run(["git", "add", "src/payments.py"], cwd=tmp_path, check=True)
    subprocess.run(["git", "commit", "-m", "init"], cwd=tmp_path, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    # Modify tracked file without staging -> `git status -s` outputs ` M src/payments.py` (leading space!)
    target.write_text("def charge(amount: int) -> bool:\n    return amount > 0\n", encoding="utf-8")
    status_out, _diff_stat, modified = get_git_summary(tmp_path)
    assert status_out.startswith(" M ")
    assert "src/payments.py" in modified


def test_extract_mentioned_files_blocks_symlink_escape(tmp_path: Path) -> None:
    outside = tmp_path / "outside.py"
    outside.write_text("SECRET = 1\n", encoding="utf-8")
    ws = tmp_path / "ws"
    ws.mkdir()
    sub = ws / "sub"
    sub.mkdir()
    link = sub / "escape.py"
    try:
        link.symlink_to(outside)
    except OSError:
        return  # Skip on environments without symlink privileges

    found = extract_mentioned_files("Check escape.py please", ws)
    assert outside.resolve() not in found
    assert found == []
