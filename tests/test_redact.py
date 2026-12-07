"""Tests for secret redaction and sensitive file blocklist."""

from __future__ import annotations

from pathlib import Path

from ag_sidekick.redact import is_sensitive_path, redact_text


def test_is_sensitive_path() -> None:
    assert is_sensitive_path(Path(".env"))
    assert is_sensitive_path(Path(".env.local"))
    assert is_sensitive_path(Path(".env.production"))
    assert is_sensitive_path(Path("certs/server.pem"))
    assert is_sensitive_path(Path("secrets/private.key"))
    assert is_sensitive_path(Path("credentials.json"))
    assert is_sensitive_path(Path("service-account-prod.json"))
    assert is_sensitive_path(Path("service_account_prod.json"))
    assert is_sensitive_path(Path("config/secrets.yaml"))
    assert is_sensitive_path(Path("prod.env"))
    assert is_sensitive_path(Path(".envrc"))
    assert is_sensitive_path("secrets\\private.key")
    assert is_sensitive_path(Path(".npmrc"))

    # Safe templates and normal source files must NOT be blocked
    assert not is_sensitive_path(Path(".env.example"))
    assert not is_sensitive_path(Path(".env.sample"))
    assert not is_sensitive_path(Path("prod.env.example"))
    assert not is_sensitive_path(Path("src/auth/jwt_service.py"))
    assert not is_sensitive_path(Path("README.md"))


def test_redact_text_catches_major_secret_types() -> None:
    gemini_key = "".join(("AIza", "SyDummySecretKeyValue1234567890abcd"))
    openai_key = "-".join(("sk", "proj", "1234567890abcdefghijklmnopqrstuvwx"))
    anthropic_key = "-".join(("sk", "ant", "api03", "1234567890abcdefghijklmnop"))
    github_tok = "_".join(("ghp", "1234567890abcdefghijklmnopqrstuvwxyz"))
    aws_key = "".join(("AKIA", "IOSFODNN7EXAMPLE"))
    jwt_tok = ".".join(
        (
            "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
            "dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        )
    )
    pem_block = "\n".join(
        (
            "-----BEGIN " + "RSA PRIVATE KEY-----",
            "MIIEpAIBAAKCAQEAtestkeydata",
            "-----END " + "RSA PRIVATE KEY-----",
        )
    )
    sample = "\n".join(
        [
            f"GEMINI_API_KEY={gemini_key}",
            f"OPENAI_API_KEY={openai_key}",
            f"ANTHROPIC_API_KEY={anthropic_key}",
            f"GITHUB_TOKEN={github_tok}",
            f"AWS_ACCESS_KEY_ID={aws_key}",
            f"Authorization: Bearer {jwt_tok}",
            "DATABASE_URL=postgres://admin:super_secret_pw@db.internal:5432/app",
            "CUSTOM_SECRET_KEY='my_real_secret_value_999'",
            pem_block,
        ]
    )

    redacted, count = redact_text(sample)
    assert count >= 9
    assert gemini_key[:25] not in redacted
    assert openai_key[:18] not in redacted
    assert anthropic_key[:12] not in redacted
    assert github_tok[:14] not in redacted
    assert aws_key not in redacted
    assert jwt_tok[:36] not in redacted
    assert "super_secret_pw" not in redacted
    assert "my_real_secret_value_999" not in redacted
    assert "MIIEpAIBAAKCAQEAtestkeydata" not in redacted
    assert "[REDACTED:PRIVATE_KEY]" in redacted

    # Idempotency check: second pass must change nothing
    redacted_again, second_count = redact_text(redacted)
    assert redacted_again == redacted
    assert second_count == 0


def test_redact_preserves_placeholders() -> None:
    sample = "GEMINI_API_KEY=your_api_key_here\nDB_PASSWORD=${DB_PASSWORD}\nTOKEN=<insert-token>"
    redacted, count = redact_text(sample)
    assert count == 0
    assert redacted == sample


def test_redact_catches_quoted_secrets_with_spaces_idempotently() -> None:
    sample = 'DB_PASSWORD="my secret pass 123"\nWEBHOOK_SECRET=\'another secret value\''
    redacted, count = redact_text(sample)
    assert count == 2
    assert "my secret pass 123" not in redacted
    assert "another secret value" not in redacted
    assert 'DB_PASSWORD="[REDACTED:ENV_SECRET]"' in redacted
    assert "WEBHOOK_SECRET='[REDACTED:ENV_SECRET]'" in redacted

    redacted_again, second_count = redact_text(redacted)
    assert redacted_again == redacted
    assert second_count == 0
