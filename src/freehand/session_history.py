"""Pure session history helpers; file locking and I/O remain in their adapters."""
from __future__ import annotations

from typing import Any


def transcript_items(data: Any) -> list[dict[str, Any]]:
    items = data.get("items") if isinstance(data, dict) else data
    if not isinstance(items, list):
        return []
    return [it for it in items if isinstance(it, dict)]


def clip_title(line: str, limit: int) -> str:
    if len(line) <= limit:
        return line
    cut = line[:limit - 1]
    space = cut.rfind(" ")
    if space > limit // 2:
        cut = cut[:space]
    return cut.rstrip(" ,;:-") + "…"


def first_user_title(items: Any) -> str:
    if not isinstance(items, list):
        return ""
    for it in items:
        if isinstance(it, dict) and it.get("role") == "user":
            content = it.get("content") or []
            if isinstance(content, str):
                text = content
            elif isinstance(content, list):
                text = "".join(c["text"] for c in content if isinstance(c, dict) and isinstance(c.get("text"), str))
            else:
                text = ""
            text = text.rsplit("</context>", 1)[-1].strip()
            return clip_title(text.splitlines()[0], 80) if text else ""
    return ""


def journal_prefix(data: bytes) -> bytes:
    end = data.rfind(b"\n") + 1
    return data[:end]
# >>> rust-anything: session-history-rs is on. `rust-anything disable ../../rust/session-history-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_session_history_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_SESSION_HISTORY") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/session-history-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("session_history_rs")
        missing = [name for name in ["transcript_items", "clip_title", "first_user_title", "journal_prefix"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["transcript_items", "clip_title", "first_user_title", "journal_prefix"]})


_rust_anything_session_history_rs()
del _rust_anything_session_history_rs
# <<< rust-anything: session-history-rs
