"""Pure model-facing output truncation shared with native Bash."""

from __future__ import annotations

from typing import Any

def truncate_middle(text: str, limit: Any, full_path: str | None) -> str:
    if not isinstance(limit, int):
        raise TypeError("limit must be integer")
    if limit <= 0 or len(text) <= limit:
        return text
    head = limit // 2
    tail = limit - head
    removed = len(text) - head - tail
    where = f"; full output: {full_path}" if full_path else ""
    return text[:head] + f"\n…[{removed} chars truncated{where}]…\n" + text[-tail:]
# >>> rust-anything: bash-format-rs is on. `rust-anything disable ../../../rust/bash-format-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_bash_format_rs():
    if __package__ != 'freehand.runtime':
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_BASH_FORMAT") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/bash-format-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("bash_format_rs")
        missing = [name for name in ["truncate_middle"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["truncate_middle"]})


_rust_anything_bash_format_rs()
del _rust_anything_bash_format_rs
# <<< rust-anything: bash-format-rs
