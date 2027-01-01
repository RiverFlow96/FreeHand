"""Open the actual workbench panel, with locally recorded metadata and no model requests."""
import json

import pytest

from freehand import session, taskboard
from freehand.runtime import osutil
from test_delegations import status
import test_server
import test_web_e2e

client = test_server.client
chrome_page = test_web_e2e.chrome_page


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_agents_panel_and_navigation(tmp_path, monkeypatch, isolated_home, client, chrome_page):
    parent = session.create(tmp_path, interactive=True, overrides={"auth": "none"})
    child = session.create(tmp_path, interactive=False,
                           overrides={"auth": "none", "model": "worker-a", "reasoning_effort": "low"})
    other = session.create(tmp_path, interactive=True, overrides={"auth": "none"})
    session.set_title(parent, "Main session")
    session.set_title(child, "Review <script>source</script>")
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "review", "Review <script>source</script>")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    with session.locked(parent):
        taskboard.register_child(root, parent.name, "review", child)
        taskboard.report(root, child.name, "working", "Reviewed <script>source</script>")
    monkeypatch.delenv("FREEHAND_SESSION")
    status(child, "done")
    taskboard.change(root, parent.name, "set", "review", "completed")
    session.write_settings({"model_catalog_url": None, "auth": "none"})
    page = chrome_page
    page.navigate(client.base + "/?token=" + client.hub.token + "#" + parent.name)
    page.wait_for("view.session === " + json.dumps(parent.name) + " && !document.getElementById('agents-toggle').hidden")
    assert page.eval("document.getElementById('agents-panel').hidden") is True
    assert page.eval("document.querySelector('#side #task-board') === null")
    assert page.eval("document.getElementById('drawer').hidden") is True
    assert page.eval("document.getElementById('tasks-toggle-count').textContent") == "Tasks 1/1"
    page.eval("document.getElementById('tasks-toggle').click()")
    page.wait_for("view.drawer === 'session-tasks' && !document.getElementById('drawer').hidden")
    assert page.eval("Boolean(document.querySelector('#drawer #task-board'))")
    assert page.eval("document.getElementById('task-count').textContent") == "1/1"
    assert page.eval("document.getElementById('task-progress').value") == 1
    assert page.eval("document.querySelector('#task-list script') === null")
    assert "Reviewed <script>source</script>" in page.eval("document.getElementById('task-partners').textContent")
    assert page.eval("document.querySelector('#task-partners script') === null")
    # The visible drawer keeps receiving the same authenticated task snapshots.
    taskboard.change(session.sessions_dir(), parent.name, "add", "test", "Independent test")
    taskboard.change(session.sessions_dir(), parent.name, "set", "test", "in_progress")
    page.wait_for("document.getElementById('task-count').textContent === '1/2'", timeout=30)
    assert page.eval("document.querySelector('#task-summary [data-status=in_progress] strong').textContent") == "1"
    assert page.eval("document.getElementById('task-progress').max") == 2
    page.eval("document.getElementById('drawer-close').click()")
    assert page.eval("document.getElementById('drawer').hidden") is True
    assert page.eval("document.getElementById('tasks-toggle').getAttribute('aria-expanded')") == "false"
    page.eval("document.getElementById('agents-toggle').click()")
    page.wait_for("!document.getElementById('agents-panel').hidden")
    text = page.eval("document.getElementById('agents-list').textContent")
    assert "Review <script>source</script>" in text and "worker-a" in text and "Completed" in text
    assert page.eval("document.querySelector('#agents-list script') === null")
    assert page.eval("document.querySelector('#agents-list .agent-history').open") is False
    assert page.eval("document.querySelector('#agents-count').textContent") == "Agents 0"
    assert page.eval("document.querySelector('#agents-list .agent-history .agent-beside').checkVisibility()") is False
    page.eval("document.querySelector('#agents-list .agent-history summary').click()")
    assert page.eval("document.querySelector('#agents-list .agent-history').open") is True
    page.eval("document.querySelector('.agent-beside').click()")
    page.wait_for("Boolean(document.querySelector('.split-secondary iframe')?.contentDocument?."
                  "querySelector('#agents-toggle:not([hidden])'))")
    assert page.eval("view.session") == parent.name
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.getElementById('tasks-toggle').click()")
    page.wait_for("!document.querySelector('.split-secondary iframe').contentDocument.getElementById('drawer').hidden")
    page.wait_for("document.querySelector('.split-secondary iframe').contentDocument.getElementById('task-count').textContent === '0/0'")
    assert page.eval("document.querySelector('.split-secondary iframe').contentDocument."
                     "getElementById('task-count').textContent") == "0/0"
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.getElementById('drawer-close').click()")
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.getElementById('agents-toggle').click()")
    page.wait_for("document.querySelector('.split-secondary iframe').contentDocument."
                  "getElementById('agents-list').textContent.includes('Main session')")
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.querySelector('.agent-open').click()")
    assert page.eval("view.session") == parent.name
    page.eval(f"void window.freehandSplit.close({json.dumps(child.name)})")
    page.wait_for("document.querySelectorAll('.split-secondary').length === 0")
    page.eval("document.querySelector('#agents-list .agent-history').open = true; "
              "document.querySelector('.agent-open').click()")
    page.wait_for("view.session === " + json.dumps(child.name) + " && !document.getElementById('agents-toggle').hidden")
    page.eval("document.getElementById('agents-toggle').click()")
    assert "Main session" in page.eval("document.getElementById('agents-list').textContent")
    page.eval("document.querySelector('.agent-open').click()")
    page.wait_for("view.session === " + json.dumps(parent.name))
    page.eval("document.getElementById('tasks-toggle').click()")
    page.eval("void openSession(" + json.dumps(other.name) + ")")
    page.wait_for("view.session === " + json.dumps(other.name) + " && document.getElementById('agents-count').textContent === 'Agents 0'")
    assert page.eval("document.getElementById('agents-list').textContent") == ""
    assert page.eval("view.drawer") == "session-tasks"
    page.wait_for("document.getElementById('task-count').textContent === '0/0'")
    assert page.eval("document.getElementById('task-count').textContent") == "0/0"
    assert page.eval("document.getElementById('task-list').textContent") == "No tasks recorded for this session."
    assert not page.exceptions


def test_frontend_panel_state_races_and_navigation():
    import shutil
    from pathlib import Path
    import subprocess

    node = shutil.which("node")
    if not node:
        pytest.skip("node unavailable")
    web = Path(__file__).resolve().parents[1] / "src" / "freehand" / "web"
    proc = subprocess.run([node, str(Path(__file__).with_name("web_agents.js")), str(web / "agents.js")],
                          capture_output=True, text=True, timeout=10)
    assert proc.returncode == 0, proc.stdout + proc.stderr
    assert proc.stdout == "ok\n"
