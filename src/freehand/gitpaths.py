"""Git path arguments must fit CreateProcessW even after quoting and adding literal pathspecs."""
from __future__ import annotations

import os
import subprocess

LIMIT = 32767 if os.name == 'nt' else None


class TooLong(ValueError):
    pass


def _units(argv: list[str]) -> int:
    # The trailing NUL for the full command, or the separator before one more argument.
    return len(subprocess.list2cmdline(argv).encode('utf-16-le', 'surrogatepass')) // 2 + 1


def batches(prefix: list[str], paths: list[str]) -> list[list[str]]:
    return batches_for_limit(prefix, paths, LIMIT)


def batches_for_limit(prefix: list[str], paths: list[str], limit: int | None) -> list[list[str]]:
    if limit is None:
        return [paths[i:i + 200] for i in range(0, len(paths), 200)]
    available = limit - _units(prefix)
    groups: list[list[str]] = []
    room = 0
    for path in paths:
        size = _units([path])
        if size > available:
            raise TooLong('A path is too long for Git on Windows. Shorten the working or session folder path.')
        if not groups or size > room or len(groups[-1]) >= 200:
            groups.append([])
            room = available
        groups[-1].append(path)
        room -= size
    return groups
# >>> rust-anything: gitpaths-rs is on. `rust-anything disable ../../rust/gitpaths-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_gitpaths_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_GITPATHS") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/gitpaths-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("gitpaths_rs")
        missing = [name for name in ["batches_for_limit"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["batches_for_limit"]})


_rust_anything_gitpaths_rs()
del _rust_anything_gitpaths_rs
# <<< rust-anything: gitpaths-rs
