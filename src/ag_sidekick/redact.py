"""Security redaction engine & sensitive file blocklist.

Runs automatically before writing ag_capsule.md and again as defense-in-depth
before copying to clipboard or sending to Mode B LLM endpoints.
"""

from __future__ import annotations

import re
from pathlib import Path

_SAFE_ENV_SUFFIXES = (".example", ".sample", ".template", ".dist", ".schema")

_SENSITIVE_EXACT_NAMES = frozenset(
    {
        ".env",
        ".envrc",
        ".npmrc",
        ".pypirc",
        ".netrc",
        ".htpasswd",
        ".pgpass",
        ".secrets",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "credentials.json",
        "client_secret.json",
        "secrets.json",
        "secrets.yaml",
        "secrets.yml",
        "secrets.toml",
        "master.key",
    }
)

_SENSITIVE_EXTENSIONS = frozenset(
    {
        ".env",
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".jks",
        ".keystore",
        ".kdbx",
    }
)

_PLACEHOLDER_RE = re.compile(
    r"^(?:"
    r"\[REDACTED(?::[A-Z0-9_]+)?\]"
    r"|your[_-].*"
    r"|<[^>]+>"
    r"|\$\{[^}]+\}"
    r"|\$[A-Z_][A-Z0-9_]*"
    r"|changeme"
    r"|replace[_-]?me"
    r"|example[_-]?.*"
    r"|dummy.*"
    r"|test[_-]?placeholder"
    r"|none|null|true|false"
    r")$",
    re.IGNORECASE,
)

# Ordered from most specific (multi-line blocks / vendor prefixes) to generic env assignments.
_DIRECT_PATTERNS: list[tuple[re.Pattern[str], str]] = [
    (
        re.compile(
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----"
        ),
        "[REDACTED:PRIVATE_KEY]",
    ),
    (re.compile(r"\bAIza[0-9A-Za-z_-]{20,}\b"), "[REDACTED:GEMINI_KEY]"),
    (re.compile(r"\bsk-ant-[A-Za-z0-9_-]{20,}\b"), "[REDACTED:ANTHROPIC_KEY]"),
    (re.compile(r"\bsk-(?:proj-|live-|test-)?[A-Za-z0-9_-]{20,}\b"), "[REDACTED:API_KEY]"),
    (re.compile(r"\brk_(?:live|test)_[A-Za-z0-9]{16,}\b"), "[REDACTED:STRIPE_KEY]"),
    (re.compile(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b"), "[REDACTED:GITHUB_TOKEN]"),
    (re.compile(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b"), "[REDACTED:GITHUB_TOKEN]"),
    (re.compile(r"\bglpat-[A-Za-z0-9_-]{20,}\b"), "[REDACTED:GITLAB_TOKEN]"),
    (re.compile(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"), "[REDACTED:SLACK_TOKEN]"),
    (re.compile(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"), "[REDACTED:AWS_KEY]"),
    (re.compile(r"\bhf_[A-Za-z0-9]{20,}\b"), "[REDACTED:HF_TOKEN]"),
    (
        re.compile(r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b"),
        "[REDACTED:JWT]",
    ),
]

_AUTH_HEADER_RE = re.compile(
    r"(?i)(\bAuthorization\s*:\s*(?:Bearer|Basic)\s+)([^\s\"'`]+)"
)
_BEARER_TOKEN_RE = re.compile(
    r"(?i)(\bBearer\s+)([A-Za-z0-9._~+/=-]{16,})"
)
_URL_CRED_RE = re.compile(
    r"([a-zA-Z][a-zA-Z0-9+.-]*://[^:\s/@]+:)([^@\s/]+)(@)"
)

_SECRET_KEY_FRAGMENT = (
    r"(?:API[_-]?KEY|SECRET(?:[_-]?KEY)?|TOKEN|PASSWORD|PASSWD|"
    r"PRIVATE[_-]?KEY|ACCESS[_-]?KEY|CLIENT[_-]?SECRET|AUTH[_-]?TOKEN|"
    r"DATABASE[_-]?URL|CONN(?:ECTION)?[_-]?STR(?:ING)?|COOKIE|SESSION[_-]?KEY|"
    r"SIGNING[_-]?KEY|ENCRYPTION[_-]?KEY|WEBHOOK[_-]?SECRET)"
)

_ENV_ASSIGN_RE = re.compile(
    rf"""(?im)(^|[\s{{,])(["']?[A-Za-z0-9_.-]*{_SECRET_KEY_FRAGMENT}[A-Za-z0-9_.-]*["']?\s*[:=]\s*)(?:"([^"\r\n]+)"|'([^'\r\n]+)'|(\$\{{[^}}]+\}}|[^\s"'`,;}}]+))"""
)


def is_sensitive_path(path: Path | str) -> bool:
    """Return True if path points to an env/secret/key file that must never be read."""
    p = Path(str(path).replace("\\", "/"))
    name = p.name.lower()
    if name in _SENSITIVE_EXACT_NAMES:
        return True
    if name.startswith(".env."):
        if any(name.endswith(sfx) for sfx in _SAFE_ENV_SUFFIXES):
            return False
        return True
    if (name.startswith("service-account") or name.startswith("service_account")) and name.endswith(".json"):
        return True
    if p.suffix.lower() in _SENSITIVE_EXTENSIONS:
        return True
    if "secret" in name and p.suffix.lower() in {".json", ".yaml", ".yml", ".toml", ".ini", ".env", ".txt", ""}:
        return True
    return False


def _is_placeholder(val: str) -> bool:
    cleaned = val.strip().strip("\"'")
    if not cleaned or len(cleaned) < 4:
        return True
    if "[REDACTED" in cleaned:
        return True
    return bool(_PLACEHOLDER_RE.match(cleaned))


def redact_text(text: str) -> tuple[str, int]:
    """Redact API keys, tokens, credentials, and secret assignments.

    Idempotent: running redact_text() a second time returns (same_text, 0).
    """
    if not text:
        return text, 0

    count = 0
    result = text

    for pattern, replacement in _DIRECT_PATTERNS:
        result, n = pattern.subn(replacement, result)
        count += n

    def _sub_auth(match: re.Match[str]) -> str:
        nonlocal count
        val = match.group(2)
        if _is_placeholder(val):
            return match.group(0)
        count += 1
        return f"{match.group(1)}[REDACTED:AUTH_TOKEN]"

    result = _AUTH_HEADER_RE.sub(_sub_auth, result)
    result = _BEARER_TOKEN_RE.sub(_sub_auth, result)

    def _sub_url_cred(match: re.Match[str]) -> str:
        nonlocal count
        pwd = match.group(2)
        if _is_placeholder(pwd):
            return match.group(0)
        count += 1
        return f"{match.group(1)}[REDACTED:PASSWORD]{match.group(3)}"

    result = _URL_CRED_RE.sub(_sub_url_cred, result)

    def _sub_env(match: re.Match[str]) -> str:
        nonlocal count
        prefix, key_part, dq_val, sq_val, bare_val = match.groups()
        if dq_val is not None:
            quote, val = '"', dq_val
        elif sq_val is not None:
            quote, val = "'", sq_val
        else:
            quote, val = "", bare_val or ""
        if _is_placeholder(val):
            return match.group(0)
        count += 1
        return f"{prefix}{key_part}{quote}[REDACTED:ENV_SECRET]{quote}"

    result = _ENV_ASSIGN_RE.sub(_sub_env, result)

    return result, count
