"""A model's real tool calls drive the session's board; no model is invoked to render it."""
import json
import threading

import pytest

from fakes import FakeResponses, call, say
from freehand import control, session, taskboard
from freehand.runtime import osutil
from freehand.runtime.agent import Agent
from repl_driver import wait_until
import test_server
import test_web_e2e

client = test_server.client
chrome_page = test_web_e2e.chrome_page
pytestmark = pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")


def task(ident, title, status):
    return {"id": ident, "title": title, "status": status}


def test_native_snapshot_validation_and_link_preservation(tmp_path, monkeypatch):
    parent, other = (session.create(tmp_path, interactive=True) for _ in range(2))
    child = session.create(tmp_path, interactive=False)
    root = session.sessions_dir()
    first = [task("worker", "Implement", "in_progress"), task("verify", "Verify", "pending")]
    assert not json.loads(taskboard.native_plan(parent, {"tasks": first}))["ok"]
    with session.locked(parent):
        assert json.loads(taskboard.native_plan(parent, {"tasks": first}))["ok"]
        assert taskboard.read(root, parent.name) == first
        assert json.loads(taskboard.native_plan(parent, {}))["tasks"] == first
        for invalid in ([first[0], first[0]], [task("bad!", "Invalid ID", "pending")],
                        [task("bad", "x" * 161, "pending")], [task("bad", "No", "unknown")],
                        [task("bad", " ", "pending")], {"bad": True}):
            assert not json.loads(taskboard.native_plan(parent, {"tasks": invalid}))["ok"]
            assert taskboard.read(root, parent.name) == first
        assert not json.loads(taskboard.native_plan(parent, {"tasks": [], "session": other.name}))["ok"]
        assert taskboard.read(root, other.name) == []
        monkeypatch.setenv("FREEHAND_SESSION", str(parent))
        taskboard.register_child(root, parent.name, "worker", child)
        assert not json.loads(taskboard.native_plan(parent, {"tasks": [task("worker", "Renamed", "pending")]}))["ok"]
        # Revision may discard old unlinked steps, but must never orphan the linked agent.
        result = json.loads(taskboard.native_plan(parent, {"tasks": []}))
        assert result["preserved_delegated_ids"] == ["worker"]
        assert taskboard.read(root, parent.name) == [first[0]]
        assert taskboard.read(root, child.name) == []
    assert taskboard.read(root, parent.name) == [first[0]]


def test_managed_worker_has_own_native_plan(tmp_path, monkeypatch):
    parent = session.create(tmp_path, interactive=True)
    child = session.create(tmp_path, interactive=False)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "outer", "Parent's task")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    with session.locked(parent):
        taskboard.register_child(root, parent.name, "outer", child)
        agent = Agent(child)
        agent.load_config()
        agent.load_prompt()
        assert "update_plan" in [t["name"] for t in agent.tools]
        with session.locked(child):
            rows = [task("inner", "Child's own checklist", "completed")]
            assert json.loads(taskboard.native_plan(child, {"tasks": rows}))["ok"]
        assert taskboard.read(root, child.name) == rows
        assert taskboard.read(root, parent.name)[0]["title"] == "Parent's task"


def test_native_tool_drives_actual_web_sidebar_and_history(tmp_path, client, chrome_page):
    initial = [task("review", "Inspect existing code", "completed"),
               task("edit", "Implement <script>change</script>", "in_progress"),
               task("test", "Run focused test", "pending")]
    final = [dict(row, status="completed") for row in initial]
    reached, release = threading.Event(), threading.Event()

    def finish_plan(_request):
        reached.set()
        assert release.wait(30)
        return [call("update_plan", 3, tasks=final)]

    fake = FakeResponses([
        [call("update_plan", 1, tasks=initial), call("bash", 2, command="printf NATIVE_PLAN_TEST")],
        finish_plan, [say("Implemented and tested")],
    ])
    try:
        session.write_settings({"api_base": fake.url, "auth": "none", "model": "fake-plan",
                                "model_catalog_url": None, "auto_titles": False})
        sid = session.create(tmp_path, interactive=True, web=True).name
        page = chrome_page
        page.navigate(client.base + "/?token=" + client.hub.token + "#" + sid)
        page.wait_for("view.session === " + json.dumps(sid))
        page.wait_for("!document.getElementById('tasks-toggle').hidden")
        page.eval("document.getElementById('tasks-toggle').click()")
        code, result = client.request(f"/api/sessions/{sid}/message", {"text": "Implement the multi-step change"})
        assert code == 200, result
        assert reached.wait(15)
        assert [t["name"] for t in fake.requests[0]["tools"]].count("update_plan") == 1
        assert client.request(f"/api/sessions/{sid}/agents")[1]["tasks"] == initial
        page.wait_for("document.getElementById('task-count').textContent === '1/3'", timeout=20)
        assert "Implement <script>change</script>" in page.eval("document.getElementById('task-list').textContent")
        assert page.eval("document.querySelector('#task-list script') === null")
        assert page.eval("document.querySelector('#task-summary [data-status=in_progress] strong').textContent") == "1"
        release.set()
        wait_until(lambda: client.request(f"/api/sessions/{sid}/agents")[1]["tasks"] == final, what="final plan")
        page.wait_for("document.getElementById('task-count').textContent === '3/3'", timeout=20)
        wait_until(lambda: not client.hub.controller(sid).busy, what="the model finishing")
        assert len(fake.requests) == 3  # exactly the scripted turns; no polling, planner or status model
        # Plan updates and the Bash call share the same first response and persist in the actual conversation history.
        records = control.history(session.sessions_dir() / sid)
        updates = [r for r in records if r["type"] == "tool" and r.get("name") == "update_plan"]
        assert [r["status"] for r in updates] == ["Plan updated", "Plan updated"]
        assert [r["output"] for r in updates] == ["1/3 completed", "3/3 completed"]
        assert all(r["ok"] for r in updates)
        assert not page.exceptions
    finally:
        release.set()
        fake.close()
