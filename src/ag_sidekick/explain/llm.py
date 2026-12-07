"""Zero-dependency streaming HTTP client for Gemini REST and OpenAI-compatible APIs."""

from __future__ import annotations

import http.client
import json
import shutil
import urllib.error
import urllib.parse
import urllib.request
from typing import Iterator

from ag_sidekick.config import SidekickConfig, resolve_provider_and_model
from ag_sidekick.redact import redact_text


class LLMError(RuntimeError):
    """Raised when the side-channel LLM request fails."""


def _is_local_endpoint(base_url: str) -> bool:
    try:
        parsed = urllib.parse.urlparse(base_url.strip())
    except Exception:
        return False
    return (parsed.hostname or "").lower() in {"localhost", "127.0.0.1", "0.0.0.0", "::1"}


def has_llm_credentials(cfg: SidekickConfig) -> tuple[bool, str]:
    """Check whether the resolved provider can make requests."""
    provider, model, base_url = resolve_provider_and_model(cfg)
    if provider == "agy":
        return bool(shutil.which("agy")), f"agy:{model}"
    if cfg.api_key:
        return True, f"{provider}:{model}"
    if provider == "openai" and _is_local_endpoint(base_url):
        return True, f"openai-local:{model}"
    return False, f"{provider}:{model}"


def _stream_gemini(
    messages: list[dict[str, str]],
    system_prompt: str,
    *,
    model: str,
    base_url: str,
    api_key: str,
    timeout: float,
) -> Iterator[str]:
    model_id = model.removeprefix("models/")
    url = f"{base_url}/models/{model_id}:streamGenerateContent?alt=sse"
    contents = []
    for msg in messages:
        role = "model" if msg.get("role") == "assistant" else "user"
        contents.append({"role": role, "parts": [{"text": msg.get("content", "")}]})

    payload = {
        "systemInstruction": {"parts": [{"text": system_prompt}]},
        "contents": contents,
        "generationConfig": {
            "temperature": 0.3,
        },
    }

    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Accept": "text/event-stream",
            "x-goog-api-key": api_key,
        },
        method="POST",
    )

    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            for raw_line in resp:
                line = raw_line.decode("utf-8", errors="replace").strip()
                if not line.startswith("data:"):
                    continue
                data_str = line[5:].strip()
                if not data_str or data_str == "[DONE]":
                    continue
                try:
                    chunk = json.loads(data_str)
                except json.JSONDecodeError:
                    continue
                candidates = chunk.get("candidates") or []
                if not candidates:
                    continue
                parts = (candidates[0].get("content") or {}).get("parts") or []
                for part in parts:
                    text = part.get("text")
                    if isinstance(text, str) and text:
                        yield text
    except urllib.error.HTTPError as exc:
        body = ""
        try:
            body = exc.read().decode("utf-8", errors="replace")[:300]
        except Exception:
            pass
        safe_body, _ = redact_text(body)
        raise LLMError(f"Gemini API HTTP {exc.code}: {safe_body or exc.reason}") from exc
    except urllib.error.URLError as exc:
        raise LLMError(f"Gemini API connection error: {exc.reason}") from exc
    except (TimeoutError, http.client.HTTPException, OSError) as exc:
        raise LLMError(f"Gemini API stream error: {exc}") from exc


def _stream_openai(
    messages: list[dict[str, str]],
    system_prompt: str,
    *,
    model: str,
    base_url: str,
    api_key: str,
    timeout: float,
) -> Iterator[str]:
    url = base_url if base_url.endswith("/chat/completions") else f"{base_url}/chat/completions"
    wire_messages = [{"role": "system", "content": system_prompt}, *messages]
    payload = {
        "model": model,
        "messages": wire_messages,
        "stream": True,
        "temperature": 0.3,
    }
    headers = {
        "Content-Type": "application/json",
        "Accept": "text/event-stream",
    }
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"

    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers=headers,
        method="POST",
    )

    try:
        with urllib.request.urlopen(req, timeout=timeout) as resp:
            for raw_line in resp:
                line = raw_line.decode("utf-8", errors="replace").strip()
                if not line.startswith("data:"):
                    continue
                data_str = line[5:].strip()
                if data_str == "[DONE]":
                    break
                if not data_str:
                    continue
                try:
                    chunk = json.loads(data_str)
                except json.JSONDecodeError:
                    continue
                choices = chunk.get("choices") or []
                if not choices:
                    continue
                delta = choices[0].get("delta") or {}
                text = delta.get("content")
                if isinstance(text, str) and text:
                    yield text
    except urllib.error.HTTPError as exc:
        body = ""
        try:
            body = exc.read().decode("utf-8", errors="replace")[:300]
        except Exception:
            pass
        safe_body, _ = redact_text(body)
        raise LLMError(f"OpenAI-compatible API HTTP {exc.code}: {safe_body or exc.reason}") from exc
    except urllib.error.URLError as exc:
        raise LLMError(f"OpenAI-compatible API connection error: {exc.reason}") from exc
    except (TimeoutError, http.client.HTTPException, OSError) as exc:
        raise LLMError(f"OpenAI-compatible API stream error: {exc}") from exc


def stream_chat(
    messages: list[dict[str, str]],
    system_prompt: str,
    cfg: SidekickConfig,
) -> Iterator[str]:
    """Stream text chunks from the configured side-channel LLM endpoint."""
    provider, model, base_url = resolve_provider_and_model(cfg)
    ok, _ = has_llm_credentials(cfg)
    if not ok:
        raise LLMError(
            "Missing API key. Set GEMINI_API_KEY (or AG_SIDEKICK_API_KEY), "
            "or point AG_SIDEKICK_BASE_URL to a local OpenAI-compatible server (e.g. Ollama)."
        )

    if provider == "agy":
        raise LLMError("Provider 'agy' uses AgyStreamSession rather than HTTP stream_chat().")
    if provider == "openai":
        yield from _stream_openai(
            messages,
            system_prompt,
            model=model,
            base_url=base_url,
            api_key=cfg.api_key,
            timeout=cfg.timeout_seconds,
        )
    else:
        yield from _stream_gemini(
            messages,
            system_prompt,
            model=model,
            base_url=base_url,
            api_key=cfg.api_key,
            timeout=cfg.timeout_seconds,
        )
