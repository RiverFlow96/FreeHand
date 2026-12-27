"""Pure, bounded Git history record decoding; process I/O stays in gitgraph."""
from __future__ import annotations

import re
from typing import Any

OID = re.compile(r"(?:[a-f0-9]{40}|[a-f0-9]{64})\Z")


def parse_ref_record(line: str) -> dict[str, Any]:
    fields = line.split("\t")
    if len(fields) != 6:
        return {"error": "Invalid Git ref data."}
    return {"fields": fields}


def parse_commit_records(raw: str) -> dict[str, Any]:
    fields = raw.split("\0")
    if fields[-1] != "" or (len(fields) - 1) % 5 != 0:
        return {"error": "Invalid Git history records."}
    commits = []
    for i in range(0, len(fields) - 1, 5):
        oid, parents, stamp, author, subject = fields[i:i + 5]
        parent_ids = parents.split()
        if not (OID.fullmatch(oid) and all(OID.fullmatch(p) for p in parent_ids)
                and re.fullmatch(r"-?\d{1,20}", stamp)):
            return {"error": "Invalid Git commit data."}
        commits.append({"oid": oid, "parents": parent_ids, "time": int(stamp),
                        "author": author[:500], "subject": subject[:2000]})
    return {"commits": commits}
# >>> rust-anything: gitgraph-records-rs is on. `rust-anything disable ../../rust/gitgraph-records-rs` removes this block.
# While this block is here, callers get the Rust port: edits to the functions it lists have no effect until the port changes too. `rust-anything map --check` tells when the original changed.
def _rust_anything_gitgraph_records_rs():
    import importlib, os, sys
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_GITGRAPH_RECORDS") == "original":
        return
    at = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../rust/gitgraph-records-rs/python"))
    sys.path.insert(0, at)
    try:
        native = importlib.import_module("gitgraph_records_rs")
        missing = [name for name in ["parse_ref_record", "parse_commit_records"] if not callable(getattr(native, name, None))]
        if missing:
            raise ImportError("the Rust module does not provide " + ", ".join(missing))
    except ImportError:
        if mode == "new":
            raise
        return
    finally:
        sys.path.remove(at)
    globals().update({name: getattr(native, name) for name in ["parse_ref_record", "parse_commit_records"]})


_rust_anything_gitgraph_records_rs()
del _rust_anything_gitgraph_records_rs
# <<< rust-anything: gitgraph-records-rs
