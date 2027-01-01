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
def _lock(root: Path, sid: str, *, purpose: str = "tasks", timeout: float = 3):
    # Independent of the model lease: a Bash command is called while that lease is held.
    if not osutil.can_lock():
        raise ValueError("Task board locking is unavailable.")
    if osutil.WINDOWS:
        directory = root.parent / "locks"
        name = purpose + "-" + hashlib.sha256(sid.encode()).hexdigest() + ".lock"
        lock_root = root.parent
    else:
        directory, name, lock_root = root / sid, purpose + ".lock", root
    path = safepath.check_within(lock_root, directory / name)
    safepath.make_parents(lock_root, path)
    flags = os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    if osutil.is_link(path):
        raise OSError("Task board lock is a link.")
    fd = os.open(path, flags, 0o600)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise OSError("Invalid task board lock.")
        deadline = time.monotonic() + timeout
        while True:
            try:
                osutil.lock(fd, exclusive=True, blocking=False)
                break
            except BlockingIOError:
                if time.monotonic() >= deadline:
                    raise ValueError("A delegation is already in progress; wait for its result." if purpose == "delegate"
                                         else "Task board is busy; retry.") from None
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


def worker_lock(root: Path, parent: str):
    """Serialize the explicit synchronous worker commands, not the task-board updates."""
    return _lock(root, parent, purpose="delegate", timeout=0)


def _eligible(root: Path, parent: str, ident: str, resume: str | None = None) -> list[dict]:
    rows = read(root, parent)
    row = next((r for r in rows if r["id"] == ident), None)
    if not row or row["status"] == "completed":
        raise ValueError("Create a pending task before delegating it.")
    relations = delegations.relations(parent)
    if relations is None or relations["truncated"]:
        raise ValueError("Cannot safely check current delegations.")
    children = relations["children"]
    same = [c for c in children if c["task_id"] == ident]
    if any(c["status"] in ("starting", "running", "unknown") for c in children):
        raise ValueError("A child is already working or its state is unknown; wait before delegating.")
    if resume:
        if not any(c["id"] == resume for c in same):
            raise ValueError("Resume requires the exact ID of a child belonging to this task and parent.")
    elif same:
        raise ValueError("This task already has a worker; use delegate --resume with its exact session ID.")
    return rows


def register_child(root: Path, parent: str, ident: str, child: Path) -> None:
    """Register before any provider call; keep exactly one reusable worker for each task."""
    path = _path(root, parent)
    with _lock(root, parent):
        rows = _eligible(root, parent, ident)
        if not delegations.register(child, next(r["title"] for r in rows if r["id"] == ident), ident):
            raise ValueError("Child could not be registered.")
        next(r for r in rows if r["id"] == ident)["status"] = "in_progress"
        session._atomic_write_json(path, {"version": 1, "tasks": rows})


def pin_plan_account(cfg: dict, account: str) -> dict:
    """An explicit account requires explicit plan auth; never relax the official-endpoint guard."""
    from freehand.runtime import agent
    pinned = {**cfg, "auth": "chatgpt", "chatgpt_account": account}
    if not account or not agent.plan_signs(pinned):
        raise ValueError("The ChatGPT account requires the official Responses endpoint, not a gateway.")
    return pinned


def prepare_resume(root: Path, parent: str, ident: str, child: str, *,
                   model: str, effort: str) -> dict:
    """Validate the exact relationship and the immutable launch model/account before any provider request."""
    from freehand import connections
    from freehand.runtime import auth, agent

    if delegations.active_parent(root) != parent:
        raise ValueError("The coordinator session is no longer active.")
    if not delegations.valid_id(child):
        raise ValueError("Invalid child session ID.")
    info = delegations.metadata(root, child)
    link = info.get("delegation", {})
    if not info or not isinstance(link, dict) or link.get("parent") != parent or link.get("task_id") != ident:
        raise ValueError("Resume requires the exact ID of a child belonging to this task and parent.")
    cfg = delegations._read(root, root / child / "config.json")
    parent_cfg = delegations._read(root, root / parent / "config.json")
    if not cfg or not parent_cfg or cfg.get("connection_id") != parent_cfg.get("connection_id"):
        raise ValueError("Delegation connection changed.")
    saved = cfg
    # Canonicalize a parent's implicit plan sign-in without changing its saved settings.
    # Earlier builds pinned the account ID but left auth=auto in the child. That combination
    # cannot sign requests. Only repair the precise legacy combination, for the same subject,
    # official destination, connection, model and effort; never change gateways or API keys.
    if agent.plan_signs(parent_cfg):
        account = auth.account_store(parent_cfg).selected()
        if not account or cfg.get("chatgpt_account") != account:
            raise ValueError("Delegation account changed; resume refused.")
        parent_cfg = pin_plan_account(parent_cfg, account)
        if cfg.get("auth") == "auto":
            cfg = pin_plan_account(cfg, account)
        elif not agent.plan_signs(cfg):
            raise ValueError("Delegation account changed; resume refused.")
    if connections.identity(parent_cfg) != connections.identity(cfg):
        raise ValueError("Delegation connection changed.")
    if (cfg.get("model") != link.get("model") or cfg.get("reasoning_effort") != link.get("effort")
            or cfg.get("service_tier") not in (None, "", "default", "standard")):
        raise ValueError("Delegation model, effort or Standard speed changed.")
    if cfg.get("model") != model or cfg.get("reasoning_effort") != effort:
        raise ValueError("Resume with the same model and effort as the original worker.")
    with _lock(root, parent):
        _eligible(root, parent, ident, child)
        if cfg != saved:
            path = root / child / "config.json"
            try:
                with session.locked(root / child):
                    if delegations._read(root, path) != saved:
                        raise ValueError("Delegation configuration changed; resume refused.")
                    session._atomic_write_json(path, cfg)
            except RuntimeError as exc:
                raise ValueError("The worker is busy; resume refused.") from exc
    return cfg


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


def note(command: str, *, implementer: bool = False) -> str:
    role = (
        "You are the implementation worker: implement the scoped task, run targeted tests/lint/build, "
        "and report changed files, commands with exit status, unmet criteria and risks. "
        "Return blockers to the coordinator; do not launch additional agents. "
        if implementer else
        "For small tasks work directly. For complex tasks, if the user authorizes delegation, "
        "use a single implementation worker (Luna if selected by the user) and a focused coordinator review "
        "(Astra Low if selected). Choose only the authorized available model/effort and Standard speed. "
        "Plan once, give acceptance criteria, and let the worker implement and test; no extra planner, QA or reviewer "
        "by default. Inspect the compact result, changed files and targeted diff; rerun deterministic checks "
        "and review security, integration, failure paths and unmet criteria deeply. Avoid rereading entire "
        "histories or reproducing the implementation. If context is very large, propose a concise handoff "
        "to a fresh session between tasks; do not compact or change the model automatically. "
    )
    local = (
        "For multi-step work keep a short task list using local Bash commands; batch updates with existing calls:\n"
        f"{command} tasks add ID 'Short task title'\n"
        f"{command} tasks set ID in_progress\n"
        f"{command} tasks list\n"
        "Statuses: pending, in_progress, completed, blocked. Complete only after validation.\n"
    )
    commands = (
        "Use the exact managed CLI for visible, one-at-a-time delegation (not codex exec or obsolete binaries):\n"
        f"{command} delegate --task-id ID --model MODEL --effort LEVEL --prompt 'Specific task'\n"
        "Wait for its compact result; set Bash timeout appropriately. For corrections resume the same worker "
        "with explicit criteria, not a new session:\n"
        f"{command} delegate --task-id ID --model MODEL --effort LEVEL --resume CHILD_ID --prompt 'Fix X'\n"
        "Keep the same account and selected model/effort. Use per-run usage, not cumulative session usage, "
        "when reviewing consumption; quota is separate. Do not launch without authorization, exceed budget, "
        "poll repeatedly, or invent progress.\n"
    )
    return "<threadcrest_work_tracking>\n" + role + "\n" + local + ("" if implementer else commands) + (
        "</threadcrest_work_tracking>"
    )
