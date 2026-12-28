"""Pure WebSocket upgrade policy shared by the reference and native transports."""


def upgrade_action(status: int) -> str:
    """Only before response.create: distinguish refusals from upstream HTTP errors."""
    if status == 101:
        return "upgrade"
    if status in (401, 429) or status >= 500:
        return "http_error"
    if 300 <= status < 400:
        return "http_error"
    return "fallback"
# >>> rust-anything: websocket-policy-rs is on. `rust-anything disable ../../../rust/websocket-policy-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_websocket_policy_rs():
    # The copied task runtime intentionally remains stdlib-only.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_WEBSOCKET_POLICY") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/websocket-policy-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("websocket_policy_rs")
        missing = [name for name in ["upgrade_action"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["upgrade_action"]})


_rust_anything_websocket_policy_rs()
del _rust_anything_websocket_policy_rs
# <<< rust-anything: websocket-policy-rs
