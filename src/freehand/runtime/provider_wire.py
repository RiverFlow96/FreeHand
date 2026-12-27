"""Pure wire-level helpers shared by the installed and copied runtime."""
from typing import Any


def sse_field(raw: bytes) -> list[str]:
    line = raw.decode("utf-8", "replace").rstrip("\r\n")
    if not line:
        return ["blank", "", ""]
    if line.startswith(":"):
        return ["comment", "", ""]
    field, _, value = line.partition(":")
    value = value[1:] if value.startswith(" ") else value
    return ["field", field, value]


def response_complete(data: Any) -> bool:
    return (isinstance(data, dict) and data.get("status") in ("completed", "incomplete")
            and isinstance(data.get("output", []), list))
# >>> rust-anything: provider-wire-rs is on. `rust-anything disable ../../../rust/provider-wire-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_provider_wire_rs():
    # A copied task runtime is intentionally stdlib only, even in a strict host test.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_PROVIDER_WIRE") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/provider-wire-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("provider_wire_rs")
        missing = [name for name in ["sse_field", "response_complete"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["sse_field", "response_complete"]})


_rust_anything_provider_wire_rs()
del _rust_anything_provider_wire_rs
# <<< rust-anything: provider-wire-rs
