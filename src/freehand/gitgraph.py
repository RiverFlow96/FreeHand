"""Bounded, read-only Git history for the human Workbench."""
from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import tempfile
import threading
from pathlib import Path

from freehand.workbench import GIT, READ_ONLY, WorkbenchError, require

MAX_BYTES = 4 * 1024 * 1024
MAX_COMMITS = 1000
OID = re.compile(r"(?:[a-f0-9]{40}|[a-f0-9]{64})\Z")


def read(root: Path, *args: str, stdin: bytes = b"", optional: bool = False) -> str:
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
        fields = line.split("\t")
        require(len(fields) == 6, "Invalid Git ref data.", 409)
        oid, kind, peeled, peeled_kind, name, symref = fields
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
    fingerprint = hashlib.sha256(json.dumps([str(root), scope, head, branch, raw, shallow]).encode()
                                 + boundary).hexdigest()
    return {"oid": head or None, "branch": branch or None, "detached": not branch}, refs, fingerprint, shallow


def graph(root: Path, query: dict) -> dict:
    scope = query.get("scope", "all")
    require(scope in ("all", "current"), "Invalid history scope.")
    raw_limit = str(query.get("limit", 100))
    require(re.fullmatch(r"[0-9]{1,4}", raw_limit), "Invalid commit graph limit.")
    limit = int(raw_limit)
    require(1 <= limit <= MAX_COMMITS, "Commit graph limit must be between 1 and 1000.")
    expected = query.get("snapshot")
    require(expected is None or re.fullmatch(r"[a-f0-9]{64}", str(expected)), "Invalid graph snapshot.")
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
        fields = raw.split("\0")
        require(fields[-1] == "" and (len(fields) - 1) % 5 == 0, "Invalid Git history records.", 409)
        for i in range(0, len(fields) - 1, 5):
            oid, parents, stamp, author, subject = fields[i:i + 5]
            parent_ids = parents.split()
            require(OID.fullmatch(oid) and all(OID.fullmatch(p) for p in parent_ids)
                    and re.fullmatch(r"-?\d{1,20}", stamp), "Invalid Git commit data.", 409)
            commits.append({"oid": oid, "parents": parent_ids, "time": int(stamp),
                            "author": author[:500], "subject": subject[:2000]})
    if state(root, scope)[2] != snapshot:
        raise WorkbenchError("History changed. Refresh the graph.", 409, code="graph_stale")
    has_more = len(commits) > limit
    return {"repo": True, "head": head, "refs": refs, "commits": commits[:limit], "snapshot": snapshot,
            "has_more": has_more, "limit": limit, "shallow": shallow, "capped": has_more and limit == MAX_COMMITS}
