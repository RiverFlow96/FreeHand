"""Read a project's explicit Markdown backlog, without invoking a model or modifying the file."""
from __future__ import annotations

import hashlib
import os
import re
import stat
from pathlib import Path

MAX_BYTES = 512 * 1024
MAX_TASKS = 1000
MAX_SELECTED = 30
MAX_PROMPT = 24_000
TASK = re.compile(r"^([ \t]*)(?:[-+*]|\d+[.)])[ \t]+\[([ xX])\][ \t]+(.+?)\s*$")
HEADING = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.+?)\s*#*\s*$")
FENCE = re.compile(r"^\s*([\x60~]{3,})(.*)$")


class TodoError(ValueError):
    pass


def read(root: Path) -> dict:
    path = root / "TODO.md"
    try:
        before = path.lstat()
    except FileNotFoundError:
        return {"file": "TODO.md", "exists": False, "revision": None, "tasks": []}
    if (not stat.S_ISREG(before.st_mode) or before.st_nlink != 1
            or getattr(before, "st_reparse_tag", 0)):
        raise TodoError("TODO.md must be a regular project file, not a link.")
    if before.st_size > MAX_BYTES:
        raise TodoError("TODO.md is larger than 512 KiB.")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    flags |= getattr(os, "O_BINARY", 0)
    with os.fdopen(os.open(path, flags), "rb") as stream:
        current = os.fstat(stream.fileno())
        if (not stat.S_ISREG(current.st_mode) or current.st_nlink != 1
                or (current.st_dev, current.st_ino) != (before.st_dev, before.st_ino)):
            raise TodoError("TODO.md changed while being opened. Refresh and try again.")
        raw = stream.read(MAX_BYTES + 1)
    if len(raw) > MAX_BYTES:
        raise TodoError("TODO.md is larger than 512 KiB.")
    try:
        source = raw.decode("utf-8-sig")
    except UnicodeError:
        raise TodoError("TODO.md must be UTF-8 Markdown.") from None
    if "\0" in source:
        raise TodoError("TODO.md is not a text file.")
    headings: list[tuple[int, str]] = []
    parents: list[tuple[int, str]] = []
    tasks: list[dict] = []
    fence: tuple[str, int] | None = None
    for line, text in enumerate(source.splitlines(), 1):
        marker = FENCE.match(text)
        if fence:
            if marker and marker[1][0] == fence[0] and len(marker[1]) >= fence[1] and not marker[2].strip():
                fence = None
            continue
        if marker and len(set(marker[1])) == 1:
            fence = (marker[1][0], len(marker[1]))
            continue
        heading = HEADING.match(text)
        if heading:
            level = len(heading[1])
            headings = [(n, name) for n, name in headings if n < level] + [(level, heading[2].strip())]
            parents = []
            continue
        match = TASK.match(text)
        if not match:
            continue
        indent = len(match[1].expandtabs(4))
        title = match[3].strip()
        parents = [(n, name) for n, name in parents if n < indent]
        tasks.append({"line": line, "title": title, "completed": match[2].lower() == "x",
                      "section": [name for _, name in headings],
                      "parents": [name for _, name in parents], "depth": min(len(parents), 8)})
        parents.append((indent, title))
        if len(tasks) > MAX_TASKS:
            raise TodoError("TODO.md has more than 1,000 checklist items. Split the backlog into smaller files.")
    return {"file": "TODO.md", "exists": True, "revision": hashlib.sha256(raw).hexdigest(), "tasks": tasks}


def prepare(root: Path, revision: object, lines: object) -> dict:
    board = read(root)
    if not board["exists"] or not isinstance(revision, str) or revision != board["revision"]:
        raise TodoError("TODO.md changed. Refresh the list and select the tasks again.")
    if (not isinstance(lines, list) or not 1 <= len(lines) <= MAX_SELECTED
            or any(type(line) is not int or line < 1 for line in lines) or len(set(lines)) != len(lines)):
        raise TodoError("Select 1 to 30 distinct pending tasks.")
    chosen = set(lines)
    selected = [task for task in board["tasks"] if task["line"] in chosen]
    if len(selected) != len(chosen) or any(task["completed"] for task in selected):
        raise TodoError("Only existing pending tasks can be selected.")
    entries = []
    for task in selected:
        context = " / ".join(task["section"] + task["parents"])
        entries.append(f"- TODO.md:{task['line']}" + (f" ({context})" if context else "") + f": {task['title']}")
    prompt = (
        "Implement only the following explicitly selected tasks from the project's root TODO.md.\n\n"
        + "\n".join(entries)
        + "\n\nRead the relevant repository instructions and source code, check the selected entries against the "
        "current TODO.md, and use a concise session plan for multi-step work. Preserve unrelated behavior and "
        "existing changes. Implement the selected tasks with focused tests and verification; report any blockers "
        "instead of guessing. Only mark a selected TODO.md checkbox completed after its implementation is verified. "
        "Leave unselected entries untouched. Do not commit, push, launch another model or change account unless "
        "explicitly authorized.\n"
    )
    if len(prompt.encode("utf-8")) > MAX_PROMPT:
        raise TodoError("The selected tasks produce a draft larger than 24 KiB. Select fewer tasks.")
    title = "TODO: " + selected[0]["title"][:100]
    if len(selected) > 1:
        title += f" (+{len(selected) - 1})"
    return {"prompt": prompt, "title": title, "count": len(selected), "revision": board["revision"]}
