"""Pure credential routing and token-expiry decisions. Inputs contain no tokens."""
from __future__ import annotations

from typing import Any

OFFICIAL = "https://api.openai.com/v1"
PLAN_SCOPE = "chatgpt.tokens.use.direct"
TERMINAL = ("invalid_grant", "invalid_refresh_token", "token_expired", "refresh_token_expired",
            "refresh_token_invalidated", "refresh_token_reused")


def _object(spec: Any) -> None:
    if not isinstance(spec, dict):
        raise ValueError("policy input must be an object")


def _strings(spec: dict, names: tuple[str, ...]) -> None:
    if not all(isinstance(spec.get(k, ""), str) for k in names):
        raise ValueError("routing fields must be strings")


def plan_signs(spec: Any) -> bool:
    _object(spec)
    _strings(spec, ("provider", "mode", "base", "named_key"))
    if (spec.get("provider") or "openai-responses") != "openai-responses":
        return False
    mode = spec.get("mode") or "auto"
    official = (spec.get("base") or OFFICIAL).rstrip("/") == OFFICIAL
    if spec.get("explicit_account"):
        return mode == "chatgpt" and not spec.get("gateway") and official
    if mode != "auto":
        # Preserve the original Python host's legacy explicit-mode decision.
        # Native connection capability independently refuses non-official plan destinations.
        return mode == "chatgpt"
    if not official:
        return False
    env = spec.get("named_key")
    if env and env != "OPENAI_API_KEY" and spec.get("custom_key_present"):
        return False
    return bool(spec.get("has_login"))


def key_name(spec: Any) -> str | None:
    _object(spec)
    _strings(spec, ("named", "base", "own", "default_key"))
    if spec.get("named"):
        return spec["named"]
    own = (spec.get("own") or "").rstrip("/")
    return spec.get("default_key") if own and (spec.get("base") or own).rstrip("/") == own else None


def _number(v: Any) -> bool:
    return type(v) in (int, float) and -2**53 <= v <= 2**53


def refresh_decision(spec: Any) -> str:
    _object(spec)
    if not spec.get("has_refresh") or (spec.get("explicit") and not spec.get("plan_usage")):
        return "login"
    expiry, now = spec.get("expires_at", 0), spec.get("now", 0)
    if not _number(expiry) or not _number(now):
        raise ValueError("expiry and clock must be numbers")
    fresh = expiry - 300 > now
    if fresh and (not spec.get("force") or (spec.get("locked") and not spec.get("same_access"))):
        return "reuse"
    return "refresh"


def terminal_refresh(code: Any) -> bool:
    return isinstance(code, str) and code in TERMINAL


def token_metadata(spec: Any) -> dict[str, Any]:
    _object(spec)
    _strings(spec, ("scope",))
    old = spec.get("old_scopes", [])
    if not isinstance(old, list) or not all(isinstance(s, str) for s in old):
        raise ValueError("previous scopes must be an array of strings")
    expires, now = spec.get("expires_in", 0), spec.get("now", 0)
    if not _number(expires) or not _number(now):
        raise ValueError("expiry and clock must be numbers")
    scopes = (spec.get("scope") or "").split() or old
    return {"scopes": scopes, "plan_usage": PLAN_SCOPE in scopes, "expires_at": float(now) + float(expires)}
# >>> rust-anything: auth-policy-rs is on. `rust-anything disable ../../../rust/auth-policy-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_auth_policy_rs():
    # A copied task runtime is intentionally stdlib only, even in a strict host test.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_AUTH_POLICY") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/auth-policy-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("auth_policy_rs")
        missing = [name for name in ["plan_signs", "key_name", "refresh_decision", "terminal_refresh", "token_metadata"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["plan_signs", "key_name", "refresh_decision", "terminal_refresh", "token_metadata"]})


_rust_anything_auth_policy_rs()
del _rust_anything_auth_policy_rs
# <<< rust-anything: auth-policy-rs
