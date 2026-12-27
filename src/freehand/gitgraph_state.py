"""Pure input validation and stable Git snapshot identity."""
from __future__ import annotations

import hashlib
import json
import re
from typing import Any


def validate_query(scope: Any, raw_limit: str, expected: str | None) -> dict[str, Any]:
    if scope not in ("all", "current"):
        return {"error": "Invalid history scope."}
    if not re.fullmatch(r"[0-9]{1,4}", raw_limit):
        return {"error": "Invalid commit graph limit."}
    limit = int(raw_limit)
    if not 1 <= limit <= 1000:
        return {"error": "Commit graph limit must be between 1 and 1000."}
    if expected is not None and not re.fullmatch(r"[a-f0-9]{64}", expected):
        return {"error": "Invalid graph snapshot."}
    return {"limit": limit}


def state_fingerprint(root: str, scope: str, head: str, branch: str, refs: str,
                      shallow: bool, boundary: bytes) -> str:
    # Keep the byte-level contract with existing clients, including the JSON
    # default separators, ASCII escapes, and the raw shallow boundary.
    return hashlib.sha256(json.dumps([root, scope, head, branch, refs, shallow]).encode()
                          + boundary).hexdigest()
# >>> rust-anything: gitgraph-state-rs is on. `rust-anything disable ../../rust/gitgraph-state-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_gitgraph_state_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_GITGRAPH_STATE") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/gitgraph-state-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("gitgraph_state_rs")
        missing = [name for name in ["validate_query", "state_fingerprint"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["validate_query", "state_fingerprint"]})


_rust_anything_gitgraph_state_rs()
del _rust_anything_gitgraph_state_rs
# <<< rust-anything: gitgraph-state-rs
