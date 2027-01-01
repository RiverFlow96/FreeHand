"""Session-local, explicit work tracking. Reading never starts a model."""
from __future__ import annotations

import hashlib
import json
import os
import stat
import time
from contextlib import contextmanager
from pathlib import Path

from freehand import delegations, safepath, session
from freehand.runtime import osutil

STATES = ("pending", "in_progress", "completed", "blocked")
MAX_TASKS = 64
FILE = "tasks.json"


def _path(root: Path, sid: str) -> Path:
    if not delegations.metadata(root, sid):
        raise ValueError("No such session.")
    return safepath.check_within(root, root / sid / FILE)


def read(root: Path, sid: str) -> list[dict]:
    path = _path(root, sid)
    if not path.exists() and not osutil.is_link(path):
        return []
    data = delegations._read(root, path)
    rows = data.get("tasks")
    if not isinstance(rows, list) or len(rows) > MAX_TASKS:
        raise ValueError("Invalid task board.")
    seen = set()
    result = []
    for row in rows:
        if (not isinstance(row, dict) or not delegations.valid_id(row.get("id"))
                or row["id"] in seen or row.get("status") not in STATES
                or not isinstance(row.get("title"), str) or not 0 < len(row["title"]) <= 160):
            raise ValueError("Invalid task board.")
        seen.add(row["id"])
        result.append({k: row[k] for k in ("id", "title", "status")})
    return result


@contextmanager
def _lock(root: Path, sid: str):
    # Independent of the model lease: a Bash command is called while that lease is held.
    if not osutil.can_lock():
        raise ValueError("Task board locking is unavailable.")
    if osutil.WINDOWS:
        directory = root.parent / "locks"
        name = "tasks-" + hashlib.sha256(sid.encode()).hexdigest() + ".lock"
        lock_root = root.parent
    else:
        directory, name, lock_root = root / sid, "tasks.lock", root
    path = safepath.check_within(lock_root, directory / name)
    safepath.make_parents(lock_root, path)
    flags = os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    if osutil.is_link(path):
        raise OSError("Task board lock is a link.")
    fd = os.open(path, flags, 0o600)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise OSError("Invalid task board lock.")
        deadline = time.monotonic() + 3
        while True:
            try:
                osutil.lock(fd, exclusive=True, blocking=False)
                break
            except BlockingIOError:
                if time.monotonic() >= deadline:
                    raise ValueError("Task board is busy; retry.") from None
                time.sleep(.025)
        try:
            yield
        finally:
            osutil.unlock(fd)
    finally:
        os.close(fd)


def current() -> tuple[Path, str]:
    root = session.sessions_dir()
    sid = delegations.active_parent(root)
    if not sid:
        raise ValueError("Run this command from the active Threadcrest session's Bash tool.")
    return root, sid


def change(root: Path, sid: str, action: str, ident: str, value: str) -> list[dict]:
    if not delegations.valid_id(ident) or len(ident) > 48:
        raise ValueError("Use a task ID of up to 48 letters, numbers, underscores or hyphens.")
    path = _path(root, sid)
    with _lock(root, sid):
        rows = read(root, sid)
        existing = next((row for row in rows if row["id"] == ident), None)
        if action == "add":
            title = " ".join(value.split())
            if not title or len(title) > 160:
                raise ValueError("Task titles must contain 1–160 characters.")
            if existing:
                if existing["title"] != title:
                    raise ValueError("Task ID already exists.")
                return rows
            if len(rows) >= MAX_TASKS:
                raise ValueError("Session task limit reached.")
            rows.append({"id": ident, "title": title, "status": "pending"})
        elif action == "set":
            if not existing or value not in STATES:
                raise ValueError("Unknown task or status.")
            existing["status"] = value
        else:
            raise ValueError("Unknown task operation.")
        session._atomic_write_json(path, {"version": 1, "tasks": rows})
        return rows


def register_child(root: Path, parent: str, ident: str, child: Path) -> None:
    """Register and mark in progress before any provider call; reject duplicate active work."""
    path = _path(root, parent)
    with _lock(root, parent):
        rows = read(root, parent)
        row = next((r for r in rows if r["id"] == ident), None)
        if not row or row["status"] == "completed":
            raise ValueError("Create a pending task before delegating it.")
        relations = delegations.relations(parent)
        if relations is None or relations["truncated"]:
            raise ValueError("Cannot safely check current delegations.")
        if any(c["task_id"] == ident and c["status"] in ("starting", "running", "unknown")
               for c in relations["children"]):
            raise ValueError("A child is already working on this task.")
        if not delegations.register(child, row["title"], ident):
            raise ValueError("Child could not be registered.")
        row["status"] = "in_progress"
        session._atomic_write_json(path, {"version": 1, "tasks": rows})


def cli_command(args) -> int:
    import sys
    try:
        root, sid = current()
        rows = read(root, sid) if args.action == "list" else change(root, sid, args.action, args.id, args.value)
    except (OSError, ValueError) as exc:
        print(f"tasks: {exc}", file=sys.stderr)
        return 2
    print(json.dumps(rows, ensure_ascii=False))
    return 0


def note(command: str) -> str:
    return (
        "<threadcrest_work_tracking>\n"
        "For multi-step work, maintain a short real task list using these local Bash commands "
        "(local state only):\n"
        f"{command} tasks add ID 'Short task title'\n"
        f"{command} tasks set ID in_progress\n"
        f"{command} tasks list\n"
        "Statuses: pending, in_progress, completed, blocked. Batch updates with existing Bash calls; complete only after validation. "
        "When explicitly authorized to delegate, use the exact command below rather than codex exec or an old CLI "
        "so the actual child session appears in the Agents panel:\n"
        f"{command} delegate --task-id ID --model MODEL --effort LEVEL --prompt 'Specific task'\n"
        "Use exact available model/effort, same configured account and Standard speed. The command waits for "
        "the child; set Bash timeout appropriately. Give the worker acceptance criteria and request changed files, "
        "test commands/results and remaining risks. Prefer local deterministic checks (tests, lint, build), "
        "then inspect the compact result and targeted diff; review security, integration and failures deeply. "
        "Do not reimplement or reread everything, or launch a separate reviewer by default. "
        "Use one agent for simple tasks; delegation consumes the selected account quota. "
        "Never delegate without authorization, exceed budget, or invent progress.\n"
        "</threadcrest_work_tracking>"
    )
