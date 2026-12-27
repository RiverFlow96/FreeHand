"""Pure Codex quota presentation and normalized account matching."""

import math
from typing import Any


def windows(snapshot: Any) -> list[dict[str, Any]]:
    if not isinstance(snapshot, dict):
        raise ValueError("quota snapshot must be an object")
    windows = []
    for key in ("primary", "secondary"):
        w = snapshot.get(key)
        if not isinstance(w, dict):
            continue
        used = w.get("usedPercent")
        if isinstance(used, bool) or not isinstance(used, (int, float)) or not math.isfinite(used):
            continue
        resets, minutes = w.get("resetsAt"), w.get("windowDurationMins")
        def positive(value: Any) -> bool:
            return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value) and value > 0
        windows.append({"id": key, "used_percent": max(0.0, min(100.0, float(used))),
                        "minutes": int(minutes) if positive(minutes) else None,
                        "resets_at": float(resets) if positive(resets) else None})
    return windows


def account_match(expected: str, actual: str, explicit: bool) -> str:
    """Inputs are normalized email addresses, never credential values."""
    if expected and actual:
        return "email" if expected == actual else "different"
    return "unverified" if explicit else "unknown"
# >>> rust-anything: limits-policy-rs is on. `rust-anything disable ../../rust/limits-policy-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_limits_policy_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_LIMITS_POLICY") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/limits-policy-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("limits_policy_rs")
        missing = [name for name in ["windows", "account_match"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["windows", "account_match"]})


_rust_anything_limits_policy_rs()
del _rust_anything_limits_policy_rs
# <<< rust-anything: limits-policy-rs
