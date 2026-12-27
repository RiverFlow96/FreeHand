"""Pure Responses request shaping, after host-side image and account resolution."""
from typing import Any


def build_response_request(spec: Any) -> dict[str, Any]:
    """Build the wire body. The boundary accepts JSON objects with normalized scalar options."""
    if not isinstance(spec, dict):
        raise ValueError("request spec must be an object")
    items = spec.get("items", [])
    tools = spec.get("tools", [])
    if not isinstance(items, list) or not all(isinstance(it, dict) for it in items) or not isinstance(tools, list):
        raise ValueError("request items and tools must be arrays of objects")
    if not all(isinstance(t, dict) for t in tools):
        raise ValueError("request items and tools must be arrays of objects")
    effort = spec.get("effort") or "medium"
    persistent = effort == "persistent"
    wire = []
    for it in items:
        kind = it.get("type")
        if kind == "reasoning" and not it.get("encrypted_content"):
            continue
        if not persistent and kind in ("reasoning_deadline", "current_time_reminder", "clock_call", "clock_call_output"):
            continue
        wire.append({k: v for k, v in it.items() if k != "id"}
                    if kind in ("message", "reasoning", "function_call") and "id" in it else it)
    plan = bool(spec.get("plan"))
    body = {
        "model": spec.get("model", ""), "instructions": spec.get("prompt", ""),
        "input": wire, "tools": tools, "parallel_tool_calls": bool(spec.get("parallel_tool_calls", True)),
        "reasoning": {"effort": effort}, "store": False,
        "include": ["reasoning.encrypted_content"], "stream": bool(spec.get("stream", True)) or plan,
    }
    if persistent:
        if spec.get("compacting"):
            body.pop("reasoning")
        else:
            body["reasoning"] = {"experimental": {"persistent": {"deadline": "24h"}}}
            body["tools"] = [*tools, {"type": "clock"}]
    if spec.get("service_tier") is not None:
        body["service_tier"] = spec["service_tier"]
    if spec.get("summary") and "reasoning" in body:
        body["reasoning"]["summary"] = spec["summary"]
    if spec.get("cache_enabled", True):
        body["prompt_cache_key"] = spec.get("session_id")
    if spec.get("max_output_tokens") is not None and not plan:
        body["max_output_tokens"] = spec["max_output_tokens"]
    return body


def deployment_name(name: str, accounts: Any) -> str:
    """Use ordered, already validated gateway/account string pairs."""
    if not isinstance(accounts, list):
        raise ValueError("accounts must be ordered pairs")
    for pair in accounts:
        if not isinstance(pair, list) or len(pair) != 2 or not all(isinstance(x, str) for x in pair):
            raise ValueError("accounts must be ordered pairs")
    for prefix, account in accounts:
        if prefix and account and name.startswith(prefix) and len(name) > len(prefix):
            return f"{prefix.rstrip('-')}/{name[len(prefix):]}@{account}"
    return name
# >>> rust-anything: responses-request-rs is on. `rust-anything disable ../../../rust/responses-request-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_responses_request_rs():
    # A copied task runtime is intentionally stdlib only, even in a strict host test.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_RESPONSES_REQUEST") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/responses-request-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("responses_request_rs")
        missing = [name for name in ["build_response_request", "deployment_name"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["build_response_request", "deployment_name"]})


_rust_anything_responses_request_rs()
del _rust_anything_responses_request_rs
# <<< rust-anything: responses-request-rs
