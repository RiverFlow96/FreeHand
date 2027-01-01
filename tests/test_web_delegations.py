"""Open the actual workbench panel, with locally recorded metadata and no model requests."""
import json

import pytest

from freehand import session, taskboard
from freehand.runtime import osutil
from test_delegations import record, status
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
    record(parent, child, monkeypatch)
    status(child, "done")
    taskboard.change(session.sessions_dir(), parent.name, "add", "review", "Review <script>source</script>")
    taskboard.change(session.sessions_dir(), parent.name, "set", "review", "completed")
    session.write_settings({"model_catalog_url": None, "auth": "none"})
    page = chrome_page
    page.navigate(client.base + "/?token=" + client.hub.token + "#" + parent.name)
    page.wait_for("view.session === " + json.dumps(parent.name) + " && !document.getElementById('agents-toggle').hidden")
    assert page.eval("document.getElementById('agents-panel').hidden") is True
    assert page.eval("document.getElementById('task-board').hidden") is False
    assert page.eval("document.getElementById('task-count').textContent") == "1/1"
    assert page.eval("document.querySelector('#task-list script') === null")
    page.eval("document.getElementById('agents-toggle').click()")
    page.wait_for("!document.getElementById('agents-panel').hidden")
    text = page.eval("document.getElementById('agents-list').textContent")
    assert "Review <script>source</script>" in text and "worker-a" in text and "Completed" in text
    assert page.eval("document.querySelector('#agents-list script') === null")
    page.eval("document.querySelector('.agent-beside').click()")
    page.wait_for("Boolean(document.querySelector('.split-secondary iframe')?.contentDocument?."
                  "querySelector('#agents-toggle:not([hidden])'))")
    assert page.eval("view.session") == parent.name
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.getElementById('agents-toggle').click()")
    page.wait_for("document.querySelector('.split-secondary iframe').contentDocument."
                  "getElementById('agents-list').textContent.includes('Main session')")
    page.eval("document.querySelector('.split-secondary iframe').contentDocument.querySelector('.agent-open').click()")
    assert page.eval("view.session") == parent.name
    page.eval(f"void window.freehandSplit.close({json.dumps(child.name)})")
    page.wait_for("document.querySelectorAll('.split-secondary').length === 0")
    page.eval("document.querySelector('.agent-open').click()")
    page.wait_for("view.session === " + json.dumps(child.name) + " && !document.getElementById('agents-toggle').hidden")
    page.eval("document.getElementById('agents-toggle').click()")
    assert "Main session" in page.eval("document.getElementById('agents-list').textContent")
    page.eval("document.querySelector('.agent-open').click()")
    page.wait_for("view.session === " + json.dumps(parent.name))
    page.eval("void openSession(" + json.dumps(other.name) + ")")
    page.wait_for("view.session === " + json.dumps(other.name) + " && document.getElementById('agents-count').textContent === 'Agents 0'")
    assert page.eval("document.getElementById('agents-list').textContent") == ""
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
