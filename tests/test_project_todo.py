"""Project Markdown backlog is read-only until the person sends the prepared draft."""
import os

import pytest

from freehand import project_todo
import test_workbench as wb

client = wb.client


def test_parse_snapshot_select_and_preserve_other_items(tmp_path):
    path = tmp_path / "TODO.md"
    content = ("# Roadmap\n## Controls\n- [ ] Better map UX\n  - [ ] Move shortcut to M\n"
               "- [x] Existing feature\n\n```md\n- [ ] Ignore fixture\n```\n"
               "## Characters\n1. [ ] New NPC <script>\n")
    path.write_text(content, encoding="utf-8")
    board = project_todo.read(tmp_path)
    assert board["exists"] and [t["line"] for t in board["tasks"]] == [3, 4, 5, 11]
    assert board["tasks"][1]["parents"] == ["Better map UX"]
    result = project_todo.prepare(tmp_path, board["revision"], [11, 4])
    assert result["count"] == 2
    assert "TODO.md:4 (Roadmap / Controls / Better map UX): Move shortcut to M" in result["prompt"]
    assert "TODO.md:11 (Roadmap / Characters): New NPC <script>" in result["prompt"]
    assert "Existing feature" not in result["prompt"] and "Ignore fixture" not in result["prompt"]
    assert path.read_text(encoding="utf-8") == content
    for lines in ([5], [2], [4, 4], [True], [], [None], "4"):
        with pytest.raises(project_todo.TodoError):
            project_todo.prepare(tmp_path, board["revision"], lines)
    path.write_text(content + "\n", encoding="utf-8")
    with pytest.raises(project_todo.TodoError, match="changed"):
        project_todo.prepare(tmp_path, board["revision"], [4])


def test_api_only_registered_project_and_no_execution(client, tmp_path):
    root = client.hub.cwd
    assert wb.get(client, "project-todo", folder=root)[1]["exists"] is False
    path = root / "TODO.md"
    path.write_text("- [ ] Implement feature\n- [x] Done\n", encoding="utf-8")
    status, board = wb.get(client, "project-todo", folder=root)
    assert status == 200 and board["tasks"][0]["title"] == "Implement feature"
    status, draft = wb.post(client, "project-todo", folder=str(root), revision=board["revision"], lines=[1])
    assert status == 200 and "Implement feature" in draft["prompt"]
    assert not client.hub.controllers
    assert path.read_text(encoding="utf-8") == "- [ ] Implement feature\n- [x] Done\n"
    assert wb.get(client, "project-todo", folder=tmp_path)[0] == 404
    assert client.request(f"/api/workbench/project-todo?folder={root}", token=False)[0] == 403
    assert wb.post(client, "project-todo", folder=str(root), revision="stale", lines=[1])[0] == 409


def test_backlog_rejects_links_and_oversized_files(tmp_path):
    root = tmp_path / "project"
    root.mkdir()
    secret = tmp_path / "private.md"
    secret.write_text("- [ ] private data", encoding="utf-8")
    path = root / "TODO.md"
    if os.name != "nt":
        path.symlink_to(secret)
        with pytest.raises(project_todo.TodoError, match="regular"):
            project_todo.read(root)
        path.unlink()
        os.link(secret, path)
        with pytest.raises(project_todo.TodoError, match="regular"):
            project_todo.read(root)
        path.unlink()
        os.mkfifo(path)
        with pytest.raises(project_todo.TodoError, match="regular"):
            project_todo.read(root)
        path.unlink()
    path.write_bytes(b"x" * (project_todo.MAX_BYTES + 1))
    with pytest.raises(project_todo.TodoError, match="larger"):
        project_todo.read(root)
