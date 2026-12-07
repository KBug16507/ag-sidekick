"""Targeted git summary and AST/regex structural signature extractor.

Never dumps full long files; extracts only class/function/interface/type signatures.
"""

from __future__ import annotations

import ast
import os
import re
import subprocess
from pathlib import Path

from ag_sidekick.platform.paths import normalize_rel_path
from ag_sidekick.redact import is_sensitive_path

MAX_FILE_BYTES = 256 * 1024

_IGNORED_DIRS = frozenset(
    {
        ".git",
        "node_modules",
        ".venv",
        "venv",
        "__pycache__",
        "dist",
        "build",
        "target",
        ".next",
        ".cache",
        "graphify-out",
        ".mypy_cache",
        ".pytest_cache",
    }
)

_MENTIONED_FILE_RE = re.compile(
    r"(?<![A-Za-z0-9_])([A-Za-z0-9_./\\-]+\.(?:"
    r"py|pyi|ts|tsx|js|jsx|mjs|mts|go|rs|java|kt|cs|c|cc|cpp|h|hpp|"
    r"rb|php|sh|sql|yaml|yml|toml|json|md"
    r"))(?![A-Za-z0-9_])"
)

_TS_SIG_RE = re.compile(
    r"^\s*(?:export\s+(?:default\s+)?)?(?:declare\s+)?(?:abstract\s+)?"
    r"(?:(?:async\s+)?function\b|class\b|interface\b|type\b|enum\b|"
    r"const\s+[A-Za-z_$][\w$]*\s*=\s*(?:async\s*)?\([^)]*\)\s*(?::[^=]+)?=>|"
    r"(?:public|private|protected|readonly|static)\s+(?:async\s+)?[A-Za-z_$][\w$]*\s*\()"
)

_GO_SIG_RE = re.compile(r"^\s*(?:package\s+\w+|type\s+[A-Za-z_]\w*\s+(?:struct|interface)\b|func\s+)")
_RUST_SIG_RE = re.compile(
    r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"(?:fn\b|struct\b|enum\b|trait\b|impl\b|type\b|mod\b)"
)
_GENERIC_CODE_RE = re.compile(
    r"^\s*(?:public|private|protected|internal|static|final|abstract|virtual|override|async|def|func|fn|class|struct|interface|enum|trait|CREATE\s+TABLE|CREATE\s+INDEX)\b"
)
_PY_FALLBACK_RE = re.compile(r"^\s*(?:async\s+def|def|class)\s+[A-Za-z_]\w*")
_CONFIG_HEADING_RE = re.compile(r"^\s*(?:#{1,3}\s+\S|\[[^\]]+\]|[A-Za-z_][\w.-]*:\s*$)")


def get_git_summary(workspace: Path, timeout: float = 0.45) -> tuple[str, str, list[str]]:
    """Run `git status -s` and `git diff --stat` with tight timeouts.

    Returns (status_text, diff_stat_text, modified_relative_paths).
    """
    if not workspace.is_dir():
        return "", "", []

    def _run_git(args: list[str]) -> str:
        try:
            proc = subprocess.run(
                ["git", *args],
                cwd=str(workspace),
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                encoding="utf-8",
                errors="replace",
                timeout=timeout,
                check=False,
            )
            return proc.stdout.rstrip("\r\n") if proc.returncode == 0 else ""
        except Exception:
            return ""

    status_out = _run_git(["status", "-s"])
    diff_stat = _run_git(["diff", "--stat"])

    modified: list[str] = []
    for line in status_out.splitlines():
        if len(line) < 4:
            continue
        raw_path = line[3:].strip()
        if " -> " in raw_path:
            raw_path = raw_path.split(" -> ", 1)[1].strip()
        raw_path = raw_path.strip('"')
        if raw_path:
            modified.append(normalize_rel_path(raw_path))

    return status_out, diff_stat, modified


def _bounded_find_filename(workspace: Path, filename: str, max_depth: int = 4) -> Path | None:
    """Resolve a bare filename inside workspace with a fast bounded walk."""
    root_depth = len(workspace.parts)
    for current_root, dirs, files in os.walk(workspace):
        cur_path = Path(current_root)
        depth = len(cur_path.parts) - root_depth
        dirs[:] = [d for d in dirs if d not in _IGNORED_DIRS and not d.startswith(".")]
        if filename in files:
            return cur_path / filename
        if depth >= max_depth:
            dirs.clear()
    return None


def extract_mentioned_files(text: str, workspace: Path) -> list[Path]:
    """Extract existing workspace file paths referenced in question/options text."""
    if not text or not workspace.is_dir():
        return []
    found: list[Path] = []
    seen: set[Path] = set()
    ws_resolved = workspace.resolve()

    for match in _MENTIONED_FILE_RE.finditer(text):
        token = normalize_rel_path(match.group(1))
        if not token:
            continue
        candidate = (ws_resolved / token).resolve()
        if candidate.is_file() and candidate not in seen:
            try:
                candidate.relative_to(ws_resolved)
                seen.add(candidate)
                found.append(candidate)
                continue
            except ValueError:
                pass
        if "/" not in token:
            located = _bounded_find_filename(ws_resolved, token)
            if located:
                located_res = located.resolve()
                if located_res not in seen:
                    try:
                        located_res.relative_to(ws_resolved)
                        seen.add(located_res)
                        found.append(located_res)
                    except ValueError:
                        pass

    return found


def _format_py_func_sig(node: ast.FunctionDef | ast.AsyncFunctionDef, indent: str = "") -> str:
    prefix = "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
    try:
        args_str = ast.unparse(node.args)
    except Exception:
        args_str = "..."
    ret = ""
    if node.returns is not None:
        try:
            ret = f" -> {ast.unparse(node.returns)}"
        except Exception:
            ret = ""
    doc = ast.get_docstring(node, clean=True)
    doc_suffix = ""
    if doc:
        first_line = doc.splitlines()[0].strip()
        if len(first_line) > 72:
            first_line = first_line[:69].rstrip() + "..."
        doc_suffix = f"  # {first_line}"
    return f"L{node.lineno}: {indent}{prefix} {node.name}({args_str}){ret}:{doc_suffix}"


def _extract_python_signatures(source: str, max_signatures: int) -> list[str]:
    try:
        tree = ast.parse(source)
    except SyntaxError:
        # Mid-edit syntax error fallback: regex for def/class headers
        sigs: list[str] = []
        for idx, line in enumerate(source.splitlines(), start=1):
            if _PY_FALLBACK_RE.match(line):
                sigs.append(f"L{idx}: {line.strip()[:140]}")
                if len(sigs) >= max_signatures:
                    break
        return sigs

    sigs = []
    for node in tree.body:
        if len(sigs) >= max_signatures:
            break
        if isinstance(node, ast.ClassDef):
            bases = []
            for base in node.bases:
                try:
                    bases.append(ast.unparse(base))
                except Exception:
                    pass
            base_part = f"({', '.join(bases)})" if bases else ""
            doc = ast.get_docstring(node, clean=True)
            doc_part = f"  # {doc.splitlines()[0].strip()[:68]}" if doc else ""
            sigs.append(f"L{node.lineno}: class {node.name}{base_part}:{doc_part}")
            for item in node.body:
                if len(sigs) >= max_signatures:
                    break
                if isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
                    sigs.append(_format_py_func_sig(item, indent="  "))
                elif isinstance(item, ast.AnnAssign) and isinstance(item.target, ast.Name):
                    try:
                        ann = ast.unparse(item.annotation)
                        sigs.append(f"L{item.lineno}:   {item.target.id}: {ann}")
                    except Exception:
                        pass
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            sigs.append(_format_py_func_sig(node))
        elif hasattr(ast, "TypeAlias") and isinstance(node, ast.TypeAlias):
            try:
                sigs.append(f"L{node.lineno}: {ast.unparse(node)[:140]}")
            except Exception:
                pass
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            name = node.target.id
            if name.isupper() or name.endswith("Type") or name.endswith("Alias"):
                try:
                    ann = ast.unparse(node.annotation)
                    sigs.append(f"L{node.lineno}: {name}: {ann}")
                except Exception:
                    pass
    return sigs


def _extract_regex_signatures(source: str, pattern: re.Pattern[str], max_signatures: int) -> list[str]:
    sigs: list[str] = []
    for idx, line in enumerate(source.splitlines(), start=1):
        if pattern.match(line):
            cleaned = line.strip()
            if len(cleaned) > 140:
                cleaned = cleaned[:137].rstrip() + "..."
            sigs.append(f"L{idx}: {cleaned}")
            if len(sigs) >= max_signatures:
                break
    return sigs


def extract_file_signatures(file_path: Path, max_signatures: int = 30) -> list[str]:
    """Extract compact structural signatures from a source file without dumping its body."""
    if is_sensitive_path(file_path):
        return ["[SKIPPED: sensitive file]"]
    if not file_path.is_file():
        return []
    try:
        size = file_path.stat().st_size
    except OSError:
        return []
    if size == 0:
        return ["(empty file)"]
    if size > MAX_FILE_BYTES:
        return [f"[SKIPPED: file exceeds {MAX_FILE_BYTES // 1024}KB]"]

    try:
        raw_bytes = file_path.read_bytes()
    except OSError:
        return []
    if b"\x00" in raw_bytes[:1024]:
        return ["[SKIPPED: binary file]"]

    source = raw_bytes.decode("utf-8", errors="replace")
    ext = file_path.suffix.lower()

    if ext in (".py", ".pyi"):
        return _extract_python_signatures(source, max_signatures)
    if ext in (".ts", ".tsx", ".js", ".jsx", ".mjs", ".mts"):
        return _extract_regex_signatures(source, _TS_SIG_RE, max_signatures)
    if ext == ".go":
        return _extract_regex_signatures(source, _GO_SIG_RE, max_signatures)
    if ext == ".rs":
        return _extract_regex_signatures(source, _RUST_SIG_RE, max_signatures)
    if ext in (".md", ".toml", ".yaml", ".yml"):
        return _extract_regex_signatures(source, _CONFIG_HEADING_RE, min(max_signatures, 15))
    return _extract_regex_signatures(source, _GENERIC_CODE_RE, max_signatures)


def _to_rel_path(file_path: Path, ws_resolved: Path) -> str:
    try:
        return normalize_rel_path(str(file_path.resolve().relative_to(ws_resolved)))
    except Exception:
        return normalize_rel_path(str(file_path))


def build_targeted_code_context(
    workspace: Path,
    question_text: str,
    trail_files: list[str],
    *,
    extra_files: list[str] | None = None,
    max_files: int = 8,
) -> tuple[str, list[str]]:
    """Build Block 3 (git status/diff + targeted structural signatures).

    Returns (markdown_text, relative_targeted_file_list).
    """
    ws_resolved = workspace.resolve() if workspace.exists() else workspace
    status_out, diff_stat, git_modified = get_git_summary(ws_resolved)

    ordered_paths: list[Path] = []
    seen_keys: set[str] = set()

    def _add_candidate(raw: Path | str) -> None:
        if len(ordered_paths) >= max_files:
            return
        p = Path(raw)
        if not p.is_absolute():
            p = ws_resolved / p
        try:
            resolved = p.resolve()
        except OSError:
            resolved = p
        key = normalize_rel_path(str(resolved))
        if key in seen_keys:
            return
        if not is_sensitive_path(resolved) and not resolved.is_file():
            return
        seen_keys.add(key)
        ordered_paths.append(resolved)

    # Priority 1: Explicitly mentioned in question/options
    for p in extract_mentioned_files(question_text, ws_resolved):
        _add_candidate(p)
    # Priority 2: Explicit caller-supplied files
    for raw in extra_files or []:
        _add_candidate(raw)
    # Priority 3: Files touched in recent agent trail
    for raw in trail_files:
        _add_candidate(raw)
    # Priority 4: Modified/untracked files from git status
    for rel in git_modified:
        _add_candidate(rel)

    sections: list[str] = []

    if status_out:
        status_lines = status_out.splitlines()[:25]
        sections.append("### Git Status (`git status -s`)\n```text\n" + "\n".join(status_lines) + "\n```")
    if diff_stat:
        diff_lines = diff_stat.splitlines()[:20]
        sections.append("### Git Diff Stat (`git diff --stat`)\n```text\n" + "\n".join(diff_lines) + "\n```")

    rel_targeted: list[str] = []
    sig_blocks: list[str] = []
    for fpath in ordered_paths:
        rel = _to_rel_path(fpath, ws_resolved)
        rel_targeted.append(rel)
        sigs = extract_file_signatures(fpath)
        if not sigs:
            continue
        sig_blocks.append(f"#### `{rel}`\n```text\n" + "\n".join(sigs) + "\n```")

    if sig_blocks:
        sections.append("### Targeted File Signatures\n" + "\n\n".join(sig_blocks))
    elif not sections:
        sections.append("_No modified or referenced source files detected in workspace._")

    return "\n\n".join(sections), rel_targeted
