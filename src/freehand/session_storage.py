"""Temporary dispatch to native atomic settings storage.

Python owns JSON encoding during the bridge phase; the Rust writer receives the
same bytes that would have been emitted by the original text writer.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import sys
from typing import Any
import uuid

from freehand.runtime import osutil


def _load_bridge():
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_SESSION_STORAGE") == "original":
        return None
    path = str(Path(__file__).resolve().parents[2] / "rust/session-storage-rs/python")
    sys.path.insert(0, path)
    try:
        from session_storage_rs import write_native
        return write_native
    except ImportError:
        if mode == "new":
            raise
        return None
    finally:
        sys.path.remove(path)


_write_native = _load_bridge()


def write_python(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.{uuid.uuid4().hex[:6]}.tmp")
    tmp.write_text(json.dumps(data, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    osutil.replace(tmp, path)


def write_json(path: Path, data: Any) -> None:
    if _write_native is None:
        write_python(path, data)
        return
    text = json.dumps(data, indent=1, ensure_ascii=False) + "\n"
    if os.name == "nt":
        text = text.replace("\n", os.linesep)
    raw_path = os.fsencode(path) if os.name != "nt" else str(path).encode("utf-8")
    _write_native(raw_path, text.encode("utf-8"))

def write_bytes(path: Path, data: bytes) -> None:
    if _write_native is None:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(f".{path.name}.{os.getpid()}.{uuid.uuid4().hex[:6]}.tmp")
        tmp.write_bytes(data)
        os.replace(tmp, path)
        return
    raw_path = os.fsencode(path) if os.name != "nt" else str(path).encode("utf-8")
    _write_native(raw_path, data)
