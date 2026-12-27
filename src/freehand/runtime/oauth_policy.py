"""Pure OAuth registration decisions. Callers supply only registration metadata."""

DYNAMIC_CLIENT_ID = "dynamic_agent_client"


def registration_client(registered: str, returned: str) -> str:
    """Keep the issued client on re-authentication, or accept a new issued ID."""
    if registered:
        if returned and returned != registered:
            return ""
        return registered
    if not returned or returned == DYNAMIC_CLIENT_ID:
        return ""
    return returned
# >>> rust-anything: oauth-policy-rs is on. `rust-anything disable ../../../rust/oauth-policy-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_oauth_policy_rs():
    # Copied task runtime remains stdlib-only.
    if __package__ != "freehand.runtime":
        return
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_OAUTH_POLICY") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../../rust/oauth-policy-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("oauth_policy_rs")
        missing = [name for name in ["registration_client"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["registration_client"]})


_rust_anything_oauth_policy_rs()
del _rust_anything_oauth_policy_rs
# <<< rust-anything: oauth-policy-rs
