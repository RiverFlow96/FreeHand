"""Pure Anthropic request cache-breakpoint calculation and non-mutating insertion."""
from typing import Any


def _integers(values: Any) -> bool:
    return isinstance(values, list) and all(type(v) is int and -(2**63) <= v < 2**63 for v in values)


def _messages(messages: Any) -> bool:
    return isinstance(messages, list) and all(isinstance(m, dict) for m in messages)


def cache_points(ends: Any, messages: Any) -> list[int]:
    if not _integers(ends) or not _messages(messages):
        raise ValueError("cache ends must be signed integers and messages objects")
    def cacheable(m: dict[str, Any]) -> bool:
        c = m.get("content")
        if m.get("role") not in ("user", "assistant") or not isinstance(c, list) or not c:
            return False
        last = c[-1]
        return (isinstance(last, dict) and last.get("type") not in ("thinking", "redacted_thinking")
                and not (last.get("type") == "text" and not last.get("text")) and "cache_control" not in last)
    used = sum(1 for m in messages if isinstance(m.get("content"), list)
               for b in m["content"] if isinstance(b, dict) and "cache_control" in b)
    points: list[int] = []
    for end in sorted(set(ends), reverse=True):
        if len(points) >= 3 - used:  # the top-level automatic point counts against the limit of four
            break
        i = min(end - 1, len(messages) - 2)
        while i >= 0 and not cacheable(messages[i]):
            i -= 1
        if i >= 0 and i not in points:
            points.append(i)
    return sorted(points)


def mark_cache_points(items: Any, points: Any) -> list[Any]:
    if not _messages(items) or (points is not None and not _integers(points)):
        raise ValueError("cache points must be signed integers and messages objects")
    if not points:
        return items
    out = list(items)
    for i in points:
        if not -len(out) <= i < len(out):
            raise ValueError("cache point index out of range")
        c = out[i].get("content")
        if not isinstance(c, list) or not c or not isinstance(c[-1], dict):
            raise ValueError("cache point must select nonempty content ending in an object")
        content = list(c)
        content[-1] = {**content[-1], "cache_control": {"type": "ephemeral"}}
        out[i] = {**out[i], "content": content}
    return out
# >>> rust-anything: cache-points-rs is on. `rust-anything disable ../../../rust/cache-points-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_cache_points_rs():
    # A copied task runtime is intentionally stdlib only, even in a strict host test.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_CACHE_POINTS") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/cache-points-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("cache_points_rs")
        missing = [name for name in ["cache_points", "mark_cache_points"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["cache_points", "mark_cache_points"]})


_rust_anything_cache_points_rs()
del _rust_anything_cache_points_rs
# <<< rust-anything: cache-points-rs
