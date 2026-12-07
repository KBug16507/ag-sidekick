//! Security redaction engine & sensitive file blocklist.
//!
//! Runs automatically before writing `ag_capsule.md` and again as defense-in-depth
//! before copying to clipboard or sending to Mode B LLM endpoints.

use regex::{Captures, Regex};
use std::path::Path;
use std::sync::OnceLock;

const SAFE_ENV_SUFFIXES: &[&str] = &[".example", ".sample", ".template", ".dist", ".schema"];

const SENSITIVE_EXACT_NAMES: &[&str] = &[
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
];

const SENSITIVE_EXTENSIONS: &[&str] = &[
    "env", "pem", "key", "p12", "pfx", "jks", "keystore", "kdbx",
];

const SECRET_EXT_WITH_NAME: &[&str] = &["json", "yaml", "yml", "toml", "ini", "env", "txt", ""];

struct RedactPatterns {
    placeholder: Regex,
    direct: Vec<(Regex, &'static str)>,
    auth_header: Regex,
    bearer_token: Regex,
    url_cred: Regex,
    env_assign: Regex,
}

fn patterns() -> &'static RedactPatterns {
    static PATTERNS: OnceLock<RedactPatterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let secret_key_fragment = concat!(
            r"(?:API[_-]?KEY|SECRET(?:[_-]?KEY)?|TOKEN|PASSWORD|PASSWD|",
            r"PRIVATE[_-]?KEY|ACCESS[_-]?KEY|CLIENT[_-]?SECRET|AUTH[_-]?TOKEN|",
            r"DATABASE[_-]?URL|CONN(?:ECTION)?[_-]?STR(?:ING)?|COOKIE|SESSION[_-]?KEY|",
            r"SIGNING[_-]?KEY|ENCRYPTION[_-]?KEY|WEBHOOK[_-]?SECRET)"
        );

        let direct = vec![
            (
                Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----").unwrap(),
                "[REDACTED:PRIVATE_KEY]",
            ),
            (Regex::new(r"\bAIza[0-9A-Za-z_-]{20,}\b").unwrap(), "[REDACTED:GEMINI_KEY]"),
            (Regex::new(r"\bsk-ant-[A-Za-z0-9_-]{20,}\b").unwrap(), "[REDACTED:ANTHROPIC_KEY]"),
            (Regex::new(r"\bsk-(?:proj-|live-|test-)?[A-Za-z0-9_-]{20,}\b").unwrap(), "[REDACTED:API_KEY]"),
            (Regex::new(r"\b(?:rk|sk)_(?:live|test)_[A-Za-z0-9]{16,}\b").unwrap(), "[REDACTED:STRIPE_KEY]"),
            (Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b").unwrap(), "[REDACTED:GITHUB_TOKEN]"),
            (Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{20,}\b").unwrap(), "[REDACTED:GITHUB_TOKEN]"),
            (Regex::new(r"\bglpat-[A-Za-z0-9_-]{20,}\b").unwrap(), "[REDACTED:GITLAB_TOKEN]"),
            (Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b").unwrap(), "[REDACTED:SLACK_TOKEN]"),
            (Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").unwrap(), "[REDACTED:AWS_KEY]"),
            (Regex::new(r"\bhf_[A-Za-z0-9]{20,}\b").unwrap(), "[REDACTED:HF_TOKEN]"),
            (
                Regex::new(r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\b").unwrap(),
                "[REDACTED:JWT]",
            ),
        ];

        RedactPatterns {
            placeholder: Regex::new(
                r"(?i)^(?:\[REDACTED(?::[A-Z0-9_]+)?\]|your[_-].*|<[^>]+>|\$\{[^}]+\}|\$[A-Z_][A-Z0-9_]*|changeme|replace[_-]?me|example[_-]?.*|dummy.*|test[_-]?placeholder|none|null|true|false)$"
            ).unwrap(),
            direct,
            auth_header: Regex::new(r#"(?i)(\bAuthorization\s*:\s*(?:Bearer|Basic)\s+)([^\s"'`]+)"#).unwrap(),
            bearer_token: Regex::new(r"(?i)(\bBearer\s+)([A-Za-z0-9._~+/=-]{16,})").unwrap(),
            url_cred: Regex::new(r"([a-zA-Z][a-zA-Z0-9+.-]*://[^:\s/@]+:)([^@\s/]+)(@)").unwrap(),
            env_assign: Regex::new(&format!(
                r#"(?im)(^|[\s{{,])(["']?[A-Za-z0-9_.-]*{secret_key_fragment}[A-Za-z0-9_.-]*["']?\s*[:=]\s*)(?:"([^"\r\n]+)"|'([^'\r\n]+)'|(\$\{{[^}}]+\}}|[^\s"'`,;}}]+))"#
            )).unwrap(),
        }
    })
}

/// Return `true` if `path` points to an env/secret/key file that must never be read.
pub fn is_sensitive_path(path: impl AsRef<Path>) -> bool {
    let normalized = path.as_ref().to_string_lossy().replace('\\', "/");
    let p = Path::new(&normalized);
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if SENSITIVE_EXACT_NAMES.contains(&name.as_str()) {
        return true;
    }
    if name.starts_with(".env.") {
        if SAFE_ENV_SUFFIXES.iter().any(|sfx| name.ends_with(sfx)) {
            return false;
        }
        return true;
    }
    if (name.starts_with("service-account") || name.starts_with("service_account"))
        && name.ends_with(".json")
    {
        return true;
    }

    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if SENSITIVE_EXTENSIONS.contains(&ext.as_str()) {
        return true;
    }
    if name.contains("secret") && SECRET_EXT_WITH_NAME.contains(&ext.as_str()) {
        return true;
    }
    false
}

fn is_placeholder(val: &str) -> bool {
    let cleaned = val.trim().trim_matches(|c| c == '"' || c == '\'');
    if cleaned.len() < 4 {
        return true;
    }
    if cleaned.contains("[REDACTED") {
        return true;
    }
    patterns().placeholder.is_match(cleaned)
}

/// Redact API keys, tokens, credentials, and secret assignments.
///
/// Idempotent: running `redact_text()` a second time returns `(same_text, 0)`.
pub fn redact_text(text: &str) -> (String, usize) {
    if text.is_empty() {
        return (String::new(), 0);
    }

    let pats = patterns();
    let mut count: usize = 0;
    let mut result = text.to_string();

    for (re, replacement) in &pats.direct {
        let mut local_n = 0usize;
        result = re
            .replace_all(&result, |_: &Captures<'_>| {
                local_n += 1;
                *replacement
            })
            .into_owned();
        count += local_n;
    }

    let mut sub_auth = |re: &Regex, input: &str| -> String {
        re.replace_all(input, |caps: &Captures<'_>| {
            let val = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            if is_placeholder(val) {
                return caps.get(0).unwrap().as_str().to_string();
            }
            count += 1;
            format!("{}[REDACTED:AUTH_TOKEN]", &caps[1])
        })
        .into_owned()
    };
    result = sub_auth(&pats.auth_header, &result);
    result = sub_auth(&pats.bearer_token, &result);

    result = pats
        .url_cred
        .replace_all(&result, |caps: &Captures<'_>| {
            let pwd = &caps[2];
            if is_placeholder(pwd) {
                return caps[0].to_string();
            }
            count += 1;
            format!("{}[REDACTED:PASSWORD]{}", &caps[1], &caps[3])
        })
        .into_owned();

    result = pats
        .env_assign
        .replace_all(&result, |caps: &Captures<'_>| {
            let prefix = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let key_part = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            let (quote, val) = if let Some(m) = caps.get(3) {
                ("\"", m.as_str())
            } else if let Some(m) = caps.get(4) {
                ("'", m.as_str())
            } else {
                ("", caps.get(5).map(|m| m.as_str()).unwrap_or(""))
            };
            if is_placeholder(val) {
                return caps[0].to_string();
            }
            count += 1;
            format!("{prefix}{key_part}{quote}[REDACTED:ENV_SECRET]{quote}")
        })
        .into_owned();

    (result, count)
}
