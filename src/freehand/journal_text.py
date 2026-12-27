"""Presentation of a user journal entry without the generated context prefix."""


def user_text(text: str) -> str:
    if text.startswith("<context>"):
        text = text.split("</context>", 1)[1] if "</context>" in text else ""
    return text.strip()
# >>> rust-anything: journal-text-rs is on. `rust-anything disable ../../rust/journal-text-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_journal_text_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_JOURNAL_TEXT") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/journal-text-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("journal_text_rs")
        missing = [name for name in ["user_text"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["user_text"]})


_rust_anything_journal_text_rs()
del _rust_anything_journal_text_rs
# <<< rust-anything: journal-text-rs
