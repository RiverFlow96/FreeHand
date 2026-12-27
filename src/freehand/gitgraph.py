"""Bounded, read-only Git history for the human Workbench."""
from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

from freehand import gitgraph_records, gitgraph_state
from freehand.workbench import GIT, READ_ONLY, WorkbenchError, require

MAX_BYTES = 4 * 1024 * 1024
MAX_COMMITS = 1000
OID = re.compile(r"(?:[a-f0-9]{40}|[a-f0-9]{64})\Z")


def _read_python(root: Path, *args: str, stdin: bytes = b"", optional: bool = False) -> str:
    """Do not execute hooks, fetch missing objects, or collect an unbounded log in memory."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_TERMINAL_PROMPT="0", GIT_NO_LAZY_FETCH="1", GIT_ALLOW_PROTOCOL="",
               GIT_NO_REPLACE_OBJECTS="1", GIT_GRAFT_FILE=os.devnull)
    try:
        with tempfile.TemporaryFile() as input_file:
            input_file.write(stdin)
            input_file.seek(0)
            with subprocess.Popen([*GIT, *READ_ONLY, *args], cwd=root, env=env, stdin=input_file,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
                timed_out = threading.Event()

                def stop():
                    timed_out.set()
                    process.kill()

                timer = threading.Timer(10, stop)
                timer.daemon = True
                timer.start()
                try:
                    data = process.stdout.read(MAX_BYTES + 1)
                    if len(data) > MAX_BYTES:
                        process.kill()
                        raise WorkbenchError("Git history output exceeded 4 MiB. Reduce the requested limit.", 409)
                    process.wait()
                    if timed_out.is_set():
                        raise WorkbenchError("Git history timed out.", 409)
                    if process.returncode != 0:
                        if optional:
                            return ""
                        raise WorkbenchError("Could not read Git history locally. Check missing objects or refs.", 409)
                    return data.decode("utf-8", errors="replace")
                finally:
                    timer.cancel()
    except OSError:
        raise WorkbenchError("Could not start Git. Is it installed?", 409) from None


def _load_history_bridge():
    mode = os.environ.get("RUST_ANYTHING_MODE")
    if mode == "old" or os.environ.get("RUST_ANYTHING_UNIT_GITGRAPH_PROCESS") == "original":
        return None
    path = str(Path(__file__).resolve().parents[2] / "rust/gitgraph-process-rs/python")
    sys.path.insert(0, path)
    try:
        from gitgraph_process_rs import read_native
        return read_native
    except ImportError:
        if mode == "new":
            raise
        return None
    finally:
        sys.path.remove(path)


_read_native = _load_history_bridge()


def read(root: Path, *args: str, stdin: bytes = b"", optional: bool = False) -> str:
    """Dispatch bounded Git history reads to Rust when its bridge is built."""
    if _read_native is None:
        return _read_python(root, *args, stdin=stdin, optional=optional)
    path = os.fsencode(root) if os.name != "nt" else str(root).encode("utf-8")
    try:
        return _read_native(path, args, stdin, optional)
    except RuntimeError as error:
        raise WorkbenchError(str(error), 409) from None


def state(root: Path, scope: str) -> tuple[dict, list[dict], str, bool]:
    head = read(root, "rev-parse", "--verify", "HEAD", optional=True).strip()
    branch = read(root, "symbolic-ref", "--short", "HEAD", optional=True).strip()
    require(bool(branch) or bool(head), "Could not resolve Git HEAD.", 409)
    require(not head or OID.fullmatch(head), "Invalid Git HEAD.", 409)
    shallow = read(root, "rev-parse", "--is-shallow-repository").strip() == "true"
    raw = read(root, "for-each-ref",
               "--format=%(objectname)%09%(objecttype)%09%(*objectname)%09%(*objecttype)%09%(refname)%09%(symref)",
               "refs/heads", "refs/remotes", "refs/tags")
    refs = []
    for line in raw.split("\n"):
        if not line:
            continue
        parsed = gitgraph_records.parse_ref_record(line)
        require("error" not in parsed, parsed.get("error", ""), 409)
        oid, kind, peeled, peeled_kind, name, symref = parsed["fields"]
        if symref:
            continue
        if kind == "tag":
            if peeled_kind == "commit":
                oid = peeled
            elif peeled_kind == "tag":
                oid = read(root, "rev-parse", "--verify", oid + "^{commit}", optional=True).strip()
                if not oid:
                    continue
            else:
                continue
        elif kind != "commit":
            continue
        require(OID.fullmatch(oid), "Invalid Git ref ID.", 409)
        namespace, label = name.removeprefix("refs/").split("/", 1)
        refs.append({"name": name, "label": label, "kind": {"heads": "local", "remotes": "remote",
                     "tags": "tag"}[namespace], "oid": oid})
    require(head or not any(ref["name"] == "refs/heads/" + branch for ref in refs),
            "Could not resolve Git HEAD.", 409)
    boundary = b""
    if shallow:
        path = Path(read(root, "rev-parse", "--git-path", "shallow").strip())
        try:
            with (root / path).open("rb") as stream:
                boundary = stream.read(MAX_BYTES + 1)
        except OSError:
            raise WorkbenchError("Could not read shallow boundary.", 409) from None
        require(len(boundary) <= MAX_BYTES, "Shallow boundary too large.", 409)
    fingerprint = gitgraph_state.state_fingerprint(str(root), scope, head, branch, raw, shallow, boundary)
    return {"oid": head or None, "branch": branch or None, "detached": not branch}, refs, fingerprint, shallow


def graph(root: Path, query: dict) -> dict:
    scope = query.get("scope", "all")
    raw_limit = str(query.get("limit", 100))
    expected = query.get("snapshot")
    parsed = gitgraph_state.validate_query(scope, raw_limit, None if expected is None else str(expected))
    require("error" not in parsed, parsed.get("error", ""))
    limit = parsed["limit"]
    head, refs, snapshot, shallow = state(root, scope)
    if expected and expected != snapshot:
        raise WorkbenchError("History changed. Refresh the graph.", 409, code="graph_stale")
    tips = {head["oid"]} if head["oid"] else set()
    if scope == "all":
        tips.update(ref["oid"] for ref in refs)
    commits = []
    if tips:
        stdin = ("\n".join(sorted(tips)) + "\n").encode()
        raw = read(root, "log", "--no-color", "--no-notes", "--no-decorate", "--topo-order",
                   f"--max-count={limit + 1}", "-z", "--format=%H%x00%P%x00%ct%x00%an%x00%s", "--stdin", "--",
                   stdin=stdin)
        parsed = gitgraph_records.parse_commit_records(raw)
        require("error" not in parsed, parsed.get("error", ""), 409)
        commits = parsed["commits"]
    if state(root, scope)[2] != snapshot:
        raise WorkbenchError("History changed. Refresh the graph.", 409, code="graph_stale")
    has_more = len(commits) > limit
    return {"repo": True, "head": head, "refs": refs, "commits": commits[:limit], "snapshot": snapshot,
            "has_more": has_more, "limit": limit, "shallow": shallow, "capped": has_more and limit == MAX_COMMITS}
