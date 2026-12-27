"""Pure call-ID pairing shared with the native runtime."""
from typing import Any


def unanswered_ids(calls: Any, answered: Any) -> list[Any]:
    if not isinstance(calls, list) or not isinstance(answered, list):
        raise ValueError("call ID lists required")
    if any(not isinstance(v, str) and v is not None for v in calls + answered):
        raise ValueError("call IDs must be strings or null")
    have = set(answered)
    return [call for call in calls if call not in have]
# >>> rust-anything: tool-pairs-rs is on. `rust-anything disable ../../../rust/tool-pairs-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_tool_pairs_rs():
    if __package__ != 'freehand.runtime':
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_TOOL_PAIRS") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/tool-pairs-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("tool_pairs_rs")
        missing = [name for name in ["unanswered_ids"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["unanswered_ids"]})


_rust_anything_tool_pairs_rs()
del _rust_anything_tool_pairs_rs
# <<< rust-anything: tool-pairs-rs
