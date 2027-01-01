"""Pure Chat/Anthropic request shaping after host-side image and account resolution."""
import hashlib
import re
from typing import Any


_INTERLEAVED_HOSTS = ("deepseek.com", "moonshot.ai", "moonshot.cn", "kimi.ai", "kimi.com", "bigmodel.cn", "z.ai",
                      "minimax.io", "minimax.cn", "minimaxi.com", "aliyuncs.com", "qwencloud.com")
_INTERLEAVED_RE = re.compile(
    r"^(?:deepseek-(?:reasoner|r\d|v3\.2|v[4-9]|flash)|kimi-k[2-9]|glm-(?:4\.[5-9]|[5-9])|"
    r"minimax-m[2-9]|qwen[3-9]|qwq)", re.I)
_MISTRAL_MODELS = ("mistral", "codestral", "devstral", "ministral", "pixtral")



MAX_TOKENS = 128000                    # max_output_tokens null = the model's maximum
CACHE_BREAKPOINTS = 4                  # the API's limit per request, the top-level automatic breakpoint included
# Models that take mid-conversation system messages; the others get harness notes as user text.
SYSTEM_MESSAGES = ("claude-opus-5-5", "claude-opus-5", "claude-opus-4-8", "claude-sonnet-5-5", "claude-haiku-5-5",
                   "claude-fable-5-2", "claude-fable-5-1", "claude-fable-5", "claude-mythos")



NO_ADAPTIVE_THINKING = ("claude-haiku-4-5", "claude-sonnet-4-5", "claude-opus-4-5", "claude-opus-4-1", "claude-opus-4-0",
                        "claude-sonnet-4-0", "claude-3")


def _chat_sends_reasoning(setting: Any, host: str, slug: str, items: list[dict[str, Any]]) -> tuple[bool, bool]:
    """(send_reasoning, fill_empty_on_tool_calls). DeepSeek, Moonshot/Kimi, Z.ai/GLM, MiniMax and Qwen expect earlier
    `reasoning_content` back during tool-call turns (DeepSeek and Kimi reject a missing field with HTTP 400); OpenRouter
    verifies `reasoning_details`. Generic compatible servers often reject unknown fields on assistant messages."""
    interleaved = (any(host.endswith(h) for h in _INTERLEAVED_HOSTS)
                   or bool(_INTERLEAVED_RE.match(slug))
                   or any(isinstance(i, dict) and i.get("reasoning_details") for i in items))
    fill_empty = (any(host.endswith(h) for h in ("deepseek.com", "moonshot.ai", "moonshot.cn", "kimi.ai", "kimi.com",
                                                 "bigmodel.cn", "z.ai"))
                  or bool(re.match(r"^(?:deepseek-(?:reasoner|r\d|v[4-9])|kimi-k[2-9]|glm-)", slug)))
    if setting in (True, "on", "true", "always"):
        return True, fill_empty
    if setting in (False, "off", "false", "never"):
        return False, False
    return interleaved or "openrouter.ai" in host, fill_empty


def _domain_matches(host: str, domain: str) -> bool:
    return host == domain or host.endswith("." + domain)


def _chat_effort(effort: Any, host: str, slug: str) -> dict[str, Any]:
    """Use the provider's field names without changing effort levels. `request_extra` overrides these fields."""
    if not effort:
        return {}
    eff = str(effort)
    off = eff in ("none", "off")
    if "openrouter.ai" in host:
        return {"reasoning": {"effort": "none" if off else eff}}
    if host.endswith(".mistral.ai") and slug.startswith("deepseek-v4"):
        # Hosted DeepSeek takes Mistral's effort field, not the native DeepSeek thinking toggle.
        return {"reasoning_effort": "none" if off else eff}
    if _domain_matches(host, "deepseek.com") or slug.startswith(("deepseek-reasoner", "deepseek-v3.2", "deepseek-v4")):
        if off:
            return {"thinking": {"type": "disabled"}}
        out: dict[str, Any] = {"thinking": {"type": "enabled"}}
        if slug.startswith(("deepseek-v4", "deepseek-flash")):
            out["reasoning_effort"] = eff
        return out
    if host.endswith(("moonshot.ai", "moonshot.cn", "kimi.ai", "kimi.com")) or slug.startswith(("kimi-k2", "kimi-k3")):
        if slug.startswith("kimi-k3"):
            return {} if off else {"reasoning_effort": eff}
        if slug.startswith("kimi-k2.7"):
            return {"thinking": {"type": "enabled"}}
        if slug.startswith(("kimi-k2.5", "kimi-k2.6")):
            return {"thinking": {"type": "disabled" if off else "enabled"}}
        return {}
    if host.endswith(("bigmodel.cn", "z.ai")) or slug.startswith(("glm-4.5", "glm-4.6", "glm-4.7", "glm-5")):
        if re.match(r"glm-(?:5\.[3-9]|[6-9])", slug):     # GLM-5.3 and later always think; disabled -> error
            return {"thinking": {"type": "enabled"}} if off else {"thinking": {"type": "enabled"},
                                                                  "reasoning_effort": eff}
        if slug.startswith("glm-5.2") and not off:
            return {"thinking": {"type": "enabled"}, "reasoning_effort": eff}
        return {"thinking": {"type": "disabled" if off else "enabled"}}
    if slug == "minimax-m4" and host in ("api.minimax.io", "api.minimax.cn", "api.minimaxi.com"):
        # M4 always reasons adaptively; off/none are not valid effort values.
        return {"reasoning_effort": eff} if eff in ("low", "medium", "high", "xhigh", "max") else {}
    if host.endswith(("minimax.io", "minimax.cn", "minimaxi.com")) or slug.startswith(("minimax-m2", "minimax-m3")):
        if slug.startswith("minimax-m3.1"):                # always thinks, low to max; disabled/none -> 400
            return {} if off else {"reasoning_effort": eff}
        if slug.startswith("minimax-m3"):
            return {"thinking": {"type": "disabled" if off else "adaptive"}}
        return {}                                              # MiniMax-M2.x always thinks
    if host.endswith(("aliyuncs.com", "qwencloud.com")):
        if off:
            return {"enable_thinking": False}
        qwen_out: dict[str, Any] = {"enable_thinking": True}
        if slug.startswith(("qwen3.8", "qwen4")):
            qwen_out["reasoning_effort"] = eff
        return qwen_out
    if host.endswith("mistral.ai") or slug.startswith(("mistral-large-4", "mistral-medium-26", "mistral-medium-3")):
        if slug.startswith("mistral-large-4"):
            return {} if off else {"reasoning_effort": eff}
        if slug.startswith(("mistral-medium-26", "mistral-medium-3")):
            return {"reasoning_effort": "none" if off else eff}
        return {}
    if _domain_matches(host, "groq.com") and slug.startswith(("gpt-oss", "qwen3")):
        if off:
            return {"reasoning_effort": "none"} if slug.startswith("qwen3") else {}
        return {"reasoning_effort": eff}
    if (_domain_matches(host, "generativelanguage.googleapis.com") or slug.startswith(("gemini-2.5", "gemini-3", "gemini-4",
                                                                         "o1", "o3", "o4", "gpt-5", "gpt-6",
                                                                         "grok-3-mini", "grok-4", "qwen3", "qwen4"))):
        if off and _domain_matches(host, "generativelanguage.googleapis.com"):
            return {}
        return {"reasoning_effort": eff}
    return {}


def _mistral_id(raw: Any, mapping: dict[str, str]) -> str:
    s = str(raw or "")
    if s in mapping:
        return mapping[s]
    clean = "".join(ch for ch in s if ch.isalnum())
    digest = hashlib.sha256(s.encode("utf-8")).hexdigest()
    cand = (clean[:9] if len(clean) >= 9 else (clean + digest)[:9]) or "call00001"
    used = set(mapping.values())
    while cand in used:
        cand = hashlib.sha256((cand + "x").encode("utf-8")).hexdigest()[:9]
    mapping[s] = cand
    return cand


def _chat_mark_anthropic_cache(messages: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """OpenRouter forwards Anthropic `cache_control` breakpoints on `anthropic/*` models."""
    out = [dict(m) for m in messages]
    targets = [0] + ([len(out) - 1] if len(out) > 1 else [])
    for idx in targets:
        c = out[idx].get("content")
        if isinstance(c, str) and c:
            out[idx] = {**out[idx], "content": [{"type": "text", "text": c, "cache_control": {"type": "ephemeral"}}]}
        elif isinstance(c, list) and c and isinstance(c[-1], dict) and "cache_control" not in c[-1]:
            blocks = list(c)
            blocks[-1] = {**blocks[-1], "cache_control": {"type": "ephemeral"}}
            out[idx] = {**out[idx], "content": blocks}
    return out


def _plain(content: Any) -> str:
    if isinstance(content, str):
        return content
    return "".join(str(p.get("text") or "") for p in content or []
                   if isinstance(p, dict) and p.get("type") in ("text", "input_text", "output_text"))


def _claude_name(model: Any) -> str:
    """The Claude model name inside a gateway's (my-gateway-claude-opus-5-5 -> claude-opus-5-5)."""
    name = str(model or "")
    i = name.find("claude-")
    return name[i:] if i >= 0 else name


def _takes_system(model: str) -> bool:
    name = _claude_name(model).lower()
    return name.startswith(SYSTEM_MESSAGES) or bool(
        re.match(r"^claude-(?:opus|sonnet|haiku|fable)-(?:[6-9]|\d{2,})", name)
    )


def _valid_image_source(source: Any) -> bool:
    """Check the source schema, not the payload: existing API-native images must keep their bytes and URLs."""
    if not isinstance(source, dict):
        return False
    if source.get("type") == "url":
        return isinstance(source.get("url"), str) and bool(source["url"])
    return (source.get("type") == "base64"
            and source.get("media_type") in ("image/png", "image/jpeg", "image/gif", "image/webp")
            and isinstance(source.get("data"), str) and bool(source["data"]))


def _normalize_parts(items: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Repair known content-part wrappers on send; the editable transcript keeps the original attachments
    and block names."""
    def part(block: Any) -> Any:
        if not isinstance(block, dict):
            return block
        kind = block.get("type")
        cache = {"cache_control": block["cache_control"]} if "cache_control" in block else {}
        if kind in ("input_text", "output_text") and isinstance(block.get("text"), str):
            return {"type": "text", "text": block["text"], **cache}
        if kind not in ("image_url", "input_image", "image"):
            return block
        raw = block.get("image_url")
        if (kind == "image_url" and isinstance(raw, dict)
                and isinstance(raw.get("url"), str) and raw["url"]):
            return block
        detail = block.get("detail")
        if kind == "image":
            source = block.get("source")
            raw = None
            if _valid_image_source(source):
                raw = (source["url"] if source["type"] == "url" else
                       f"data:{source['media_type']};base64,{source['data']}")
        # Models sometimes paste an entire image block into its own image_url field.
        while isinstance(raw, dict):
            detail = raw.get("detail", detail)
            if isinstance(raw.get("url"), str) and raw["url"]:
                raw = raw["url"]
                break
            raw = raw.get("image_url")
        if isinstance(raw, str) and raw:
            url = {"url": raw}
            if detail in ("auto", "low", "high"):
                url["detail"] = detail
            return {"type": "image_url", "image_url": url, **cache}
        return {"type": "text", "text": "[harness] image not sent: missing or invalid image URL or source.",
                **cache}

    return [{**m, "content": [part(b) for b in m["content"]]} if isinstance(m.get("content"), list) else m
            for m in items]


def _sendable(items: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """What of the transcript can go out; the transcript itself keeps everything. The API rejects a thinking block
    without its signature (a reply cut off mid-thinking), redacted thinking without data and an empty text block,
    and a message left with no content; any of them would fail every later request of the session."""
    def ok(b: Any) -> bool:
        if not isinstance(b, dict):
            return True
        kind = b.get("type")
        if kind == "thinking":
            return bool(b.get("signature"))
        if kind == "redacted_thinking":
            return bool(b.get("data"))
        if kind == "text":
            return bool(b.get("text"))
        return True
    out = []
    for m in items:
        c = m.get("content")
        if isinstance(c, list):
            kept = [b for b in c if ok(b)]
            if not kept:
                continue
            m = m if len(kept) == len(c) else {**m, "content": kept}
        elif not c:
            continue
        out.append(m)
    return out


def _joined_results(messages: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Consecutive user messages made only of tool results go out as one; the transcript keeps one per result.
    Anthropic's API joins them itself. An Anthropic-compatible endpoint that does not finds the later results of
    parallel calls missing from the message after the calls and refuses every request of the session."""
    def results(m: dict[str, Any]) -> bool:
        c = m.get("content")
        return (m.get("role") == "user" and isinstance(c, list) and bool(c)
                and all(isinstance(b, dict) and b.get("type") == "tool_result" for b in c))
    out: list[dict[str, Any]] = []
    for m in messages:
        if out and results(m) and results(out[-1]):
            out[-1] = {**out[-1], "content": out[-1]["content"] + m["content"]}
        else:
            out.append(m)
    return out


def _objects(value: Any) -> bool:
    return isinstance(value, list) and all(isinstance(it, dict) for it in value)


def _spec(spec: Any) -> None:
    if not isinstance(spec, dict):
        raise ValueError("request spec must be an object")
    if not _objects(spec.get("items", [])) or not _objects(spec.get("tools", [])):
        raise ValueError("request items and tools must be arrays of objects")
    if not all(isinstance(spec.get(key, ""), str) for key in ("model", "original_model", "host", "raw", "slug")):
        raise ValueError("model and routing fields must be strings")
    if not all(all(key in t for key in ("name", "description", "parameters")) for t in spec.get("tools", [])):
        raise ValueError("invalid tool spec")



def build_chat_request(spec: Any) -> dict[str, Any]:
    _spec(spec)
    if not isinstance(spec.get("extra", {}), dict):
        raise ValueError("extra must be an object")
    host, raw, slug = (spec.get(k, "") for k in ("host", "raw", "slug"))
    items = spec.get("items", [])
    # The original uses the pre-materialized transcript for this check.
    send_reasoning, fill_empty = _chat_sends_reasoning(spec.get("send_reasoning", "auto"), host, slug, items)
    if spec.get("history_reasoning_details") and spec.get("send_reasoning") not in (False, "off", "false", "never"):
        send_reasoning = True
    mistral = host.endswith("mistral.ai") or slug.startswith(_MISTRAL_MODELS)
    id_map: dict[str, str] = {}
    messages = [{"role": "system", "content": spec.get("prompt", "")}]
    for it in _normalize_parts(items):
        role = it.get("role")
        if role == "assistant":
            m = dict(it) if send_reasoning else {
                k: v for k, v in it.items() if k not in ("reasoning_content", "reasoning", "reasoning_details")}
            has_reasoning = bool(m.get("reasoning_content") or m.get("reasoning") or m.get("reasoning_details"))
            if not m.get("content") and not m.get("tool_calls") and not (send_reasoning and has_reasoning):
                continue
            if m.get("content") is None:
                m["content"] = ""
            if send_reasoning and fill_empty and m.get("tool_calls") and "reasoning_content" not in m:
                m["reasoning_content"] = str(m.get("reasoning") or "")
            if mistral and m.get("tool_calls"):
                if not _objects(m["tool_calls"]):
                    raise ValueError("invalid tool calls")
                m["tool_calls"] = [{**tc, "id": _mistral_id(tc.get("id"), id_map)} for tc in m["tool_calls"]]
            messages.append(m)
        elif role == "tool" and mistral:
            messages.append({**it, "tool_call_id": _mistral_id(it.get("tool_call_id"), id_map)})
        else:
            if mistral and role == "user" and messages and messages[-1].get("role") == "tool":
                messages.append({"role": "assistant", "content": "Done."})
            messages.append({**it, "content": _plain(it.get("content"))} if role == "tool" else it)
    if "openrouter.ai" in host and ("anthropic/" in raw or slug.startswith("claude-")):
        messages = _chat_mark_anthropic_cache(messages)
    stream = bool(spec.get("stream", True))
    tools = [{"type": "function", "function": {"name": t["name"], "description": t["description"],
                                              "parameters": t["parameters"]}} for t in spec.get("tools", [])]
    body = {"model": spec.get("model", ""), "messages": messages, "tools": tools, "stream": stream}
    if stream and not spec.get("no_stream_options"):
        body["stream_options"] = {"include_usage": True}
    if spec.get("max_output_tokens") is not None:
        key = "max_completion_tokens" if slug.startswith(("o1", "o3", "o4", "gpt-5", "gpt-6")) else "max_tokens"
        body[key] = spec["max_output_tokens"]
    body.update(_chat_effort(spec.get("effort"), host, slug))
    body.update(spec.get("extra", {}))
    return body


def anthropic_history(items: Any) -> list[dict[str, Any]]:
    if not _objects(items):
        raise ValueError("request items and tools must be arrays of objects")
    return _joined_results(_sendable(items))


def build_anthropic_request(spec: Any) -> dict[str, Any]:
    _spec(spec)
    requested_model = spec.get("original_model", spec.get("model", ""))
    old = _claude_name(requested_model).startswith(NO_ADAPTIVE_THINKING)
    max_tokens = spec.get("max_output_tokens")
    if max_tokens is None:
        max_tokens = 64000 if old else MAX_TOKENS
    # The caller materializes any local images between preparing the history and this final step.
    messages = spec.get("items", [])
    system = _takes_system(requested_model)
    messages = [dict(m, role="user") if m.get("role") == "system" and not (
        system and (i + 1 == len(messages) or messages[i + 1].get("role") == "assistant")) else m
        for i, m in enumerate(messages)]
    tools = [{"name": t["name"], "description": t["description"], "input_schema": t["parameters"],
              "eager_input_streaming": True} for t in spec.get("tools", [])]
    params = {"model": spec.get("model", ""), "max_tokens": max_tokens, "system": spec.get("prompt", ""),
              "messages": messages, "tools": tools, "cache_control": {"type": "ephemeral"}}
    effort = str(spec.get("effort") or "medium")
    if not old and effort in ("none", "off"):
        params["thinking"] = {"type": "disabled"}
    elif not old:
        thinking = {"type": "adaptive"}
        if spec.get("summary"):
            thinking["display"] = "summarized"
        params["thinking"] = thinking
        params["output_config"] = {"effort": effort}
    if not spec.get("parallel_tool_calls", True):
        params["tool_choice"] = {"type": "auto", "disable_parallel_tool_use": True}
    return params

# >>> rust-anything: other-requests-rs is on. `rust-anything disable ../../../rust/other-requests-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_other_requests_rs():
    # A copied task runtime is intentionally stdlib only, even in a strict host test.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_OTHER_REQUESTS") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/other-requests-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("other_requests_rs")
        missing = [name for name in ["build_chat_request", "anthropic_history", "build_anthropic_request"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["build_chat_request", "anthropic_history", "build_anthropic_request"]})


_rust_anything_other_requests_rs()
del _rust_anything_other_requests_rs
# <<< rust-anything: other-requests-rs
