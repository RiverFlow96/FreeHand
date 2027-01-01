"""Local session relationships for headless agents launched by another agent's Bash tool.

This is observation only: it does not start agents, change prompts, expose credentials,
or infer a relationship from commands, project names or the contents of a transcript.
"""
from __future__ import annotations

import json
import os
import re
import stat
from pathlib import Path
from typing import Any

from freehand import safepath, session
from freehand.runtime import osutil

ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,127}\Z")
METADATA_LIMIT = 256 * 1024
MAX_SCAN = 10000
MAX_CHILDREN = 100


def valid_id(value: Any) -> bool:
    return isinstance(value, str) and bool(ID.fullmatch(value))


def _regular(root: Path, path: Path) -> Path:
    path = safepath.check_within(root, path)
    if osutil.is_link(path) or not stat.S_ISREG(path.lstat().st_mode):
        raise OSError("not a regular file")
    return path


def _read(root: Path, path: Path) -> dict[str, Any]:
    try:
        path = _regular(root, path)
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        with os.fdopen(os.open(path, flags), "rb") as handle:
            info = os.fstat(handle.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > METADATA_LIMIT:
                return {}
            data = handle.read(METADATA_LIMIT + 1)
        value = json.loads(data) if len(data) <= METADATA_LIMIT else None
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError, UnicodeError):
        return {}


def metadata(root: Path, sid: str) -> dict[str, Any]:
    if not valid_id(sid):
        return {}
    value = _read(root, root / sid / "session.json")
    return value if value.get("id") == sid else {}


def running(root: Path, sid: str) -> bool | None:
    """Observe the existing runtime lease, not a PID that could be reused after a crash."""
    if not osutil.can_lock():
        return None
    path = session.session_lock_path(root / sid)
    # On Windows the existing runtime stores these leases under FREEHAND_HOME/locks.
    lock_root = root.parent if osutil.WINDOWS else root
    try:
        path = _regular(lock_root, path)
        fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
    except FileNotFoundError:
        return False
    except OSError:
        return None
    try:
        osutil.lock(fd, exclusive=False, blocking=False)
    except BlockingIOError:
        return True
    except OSError:
        return None
    else:
        osutil.unlock(fd)
        return False
    finally:
        os.close(fd)


def active_parent(root: Path) -> str | None:
    """FREEHAND_SESSION is set by Agent.tool_bash; accept only a live, local session."""
    raw = os.environ.get("FREEHAND_SESSION")
    if not raw:
        return None
    try:
        path = Path(raw)
        if not path.is_absolute() or path.parent.resolve() != root.resolve() or osutil.is_link(path):
            return None
        sid = path.name
        if metadata(root, sid) and running(root, sid) is True:
            return sid
    except (OSError, ValueError):
        pass
    return None


def _text(value: Any, limit: int = 120) -> str:
    return " ".join(value.split())[:limit] if isinstance(value, str) else ""


def register(child: Path, task: str, task_id: str | None = None) -> bool:
    """Record a new child once, before its first model request. Resuming never reparents it."""
    root = session.sessions_dir()
    parent = active_parent(root)
    if not parent or parent == child.name:
        return False
    info = metadata(root, child.name)
    if not info or info.get("delegation"):
        return False
    cfg = _read(root, child / "config.json")
    info["delegation"] = {"parent": parent, "title": _text(task, 96),
                          "model": _text(cfg.get("model")), "effort": _text(cfg.get("reasoning_effort"), 32)}
    if task_id is not None:
        info["delegation"]["task_id"] = task_id
    try:
        session._atomic_write_json(child / "session.json", info)
    except OSError:
        return False
    return True


def _link(info: dict[str, Any]) -> dict[str, Any]:
    value = info.get("delegation")
    return value if isinstance(value, dict) else {}


def _row(root: Path, sid: str, info: dict[str, Any]) -> dict[str, Any]:
    link = _link(info)
    meta = _read(root, root / sid / ".state" / "meta.json")
    live = running(root, sid)
    raw_status = meta.get("status")
    if live is True:
        status = "running"
    elif live is None:
        status = "unknown"
    elif raw_status in ("done", "replied"):
        status = "completed"
    elif raw_status == "idle":
        status = "idle"
    elif raw_status in ("blocked", "needs_feedback"):
        status = raw_status
    elif raw_status in ("error", "stopped_usage_limit"):
        status = "failed"
    elif raw_status == "interrupted" or raw_status == "running":
        # A program killed before it could save finish must not appear as completed.
        status = "interrupted"
    elif not meta:
        status = "starting"
    else:
        status = "unknown"
    from freehand import taskboard
    progress = taskboard.worker_report(root, sid)
    activity = []
    for path in (root / sid / ".state" / "meta.json", root / sid / "log" / "journal.jsonl",
                 root / sid / taskboard.REPORT_FILE):
        try:
            activity.append(_regular(root, path).stat().st_mtime)
        except (OSError, ValueError):
            pass
    return {"id": sid, "title": _text(info.get("title")) or _text(link.get("title")) or "Untitled agent",
            "launch_model": _text(link.get("model")), "launch_effort": _text(link.get("effort"), 32),
            "task_id": link.get("task_id") if valid_id(link.get("task_id")) else None,
            "status": status, "progress": progress, "last_activity": max(activity, default=None),
            "model_calls": meta.get("model_calls") if type(meta.get("model_calls")) is int else None}


def relations(sid: str) -> dict[str, Any] | None:
    """Direct children only; a child's own panel shows its next level. Never read full transcripts."""
    root = session.sessions_dir()
    current = metadata(root, sid)
    if not current:
        return None
    parent_id = _link(current).get("parent")
    parent_info = metadata(root, parent_id)
    parent = {"id": parent_id, "title": _text(parent_info.get("title")) or
              _text(_link(parent_info).get("title")) or "Parent session"} if parent_info and parent_id != sid else None
    matched = []
    truncated = False
    try:
        with os.scandir(root) as entries:
            for index, entry in enumerate(entries):
                if index >= MAX_SCAN:
                    truncated = True
                    break
                if entry.name == sid or not valid_id(entry.name) or not entry.is_dir(follow_symlinks=False):
                    continue
                info = metadata(root, entry.name)
                if info and _link(info).get("parent") == sid:
                    matched.append((entry.name, info))
    except OSError:
        truncated = True
    # Stable order, newest first; the UI can open nested agents from each child.
    matched.sort(key=lambda pair: pair[0], reverse=True)
    active = []
    rest = []
    for child_id, info in matched:
        row = _row(root, child_id, info)
        (active if row["status"] == "running" else rest).append(row)
    return {"parent": parent, "children": (active + rest)[:MAX_CHILDREN], "total": len(matched),
            "running": len(active), "truncated": truncated or len(matched) > MAX_CHILDREN}
