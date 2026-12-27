"""Pure configuration and connection helpers for the incremental Rust port."""
from __future__ import annotations

from copy import deepcopy
import json
from typing import Any


def connection_config(settings: dict, keys: list[str]) -> dict:
    return {key: deepcopy(settings[key]) for key in keys if key in settings}


def profile_problem(profiles: Any) -> str | None:
    if not isinstance(profiles, dict) or len(profiles) > 100:
        return "Invalid connection profiles."
    if not all(isinstance(cid, str) and isinstance(p, dict) and isinstance(p.get("name"), str)
               and isinstance(p.get("config"), dict) for cid, p in profiles.items()):
        return "Each saved connection needs an ID, a name and a configuration object."
    return None


def fit_effort(effort: Any, efforts: list[str], levels: list[str], default: str) -> Any:
    """Nearest offered fixed reasoning level; ties favor higher, never off."""
    if not efforts or effort in efforts:
        return effort
    at = levels.index(effort) if effort in levels else levels.index(default)
    choices = [e for e in efforts if e not in ("none", "persistent")]
    if not choices:
        return "none" if "none" in efforts else effort
    return min(choices, key=lambda e: (abs(levels.index(e) - at), -levels.index(e)))


def model_list(models: Any) -> dict[str, Any]:
    """Validate normalized IDs; return an error for the existing Workbench adapter."""
    if not isinstance(models, list):
        return {"error": "models is a list of model IDs."}
    clean = []
    seen: set[str] = set()
    for name in models:
        if not isinstance(name, str):
            return {"error": "models is a list of model IDs."}
        name = name.strip()
        if not name:
            continue
        if len(name) > 1000:
            return {"error": f"Each model ID is 1-1000 characters (got {len(name)})."}
        if any(ord(c) < 32 or ord(c) == 127 for c in name):
            return {"error": "Each model ID must be a single line without control characters."}
        if name not in seen:
            seen.add(name)
            clean.append(name)
    if len(clean) > 1000:
        return {"error": f"models is a list of up to 1000 model IDs (got {len(clean)})."}
    size = len(json.dumps(clean))
    if size > 100_000:
        return {"error": f"models is a list whose JSON is up to 100000 characters (got {size})."}
    return {"models": clean}
# >>> rust-anything: session-config-rs is on. `rust-anything disable ../../rust/session-config-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_session_config_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_SESSION_CONFIG") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/session-config-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("session_config_rs")
        missing = [name for name in ["fit_effort", "model_list"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["fit_effort", "model_list"]})


_rust_anything_session_config_rs()
del _rust_anything_session_config_rs
# <<< rust-anything: session-config-rs
