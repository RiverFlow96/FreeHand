"""Real local commands, lease-linked subagents and independent state checks; fake model only."""
import json
import os
import shlex
import sys
import threading
from pathlib import Path

import pytest

from fakes import FakeResponses, call, say
from freehand import cli, delegations, session, taskboard
from freehand.runtime import osutil
from freehand.runtime.agent import Agent
from test_server import Client


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_board_is_durable_and_scoped(tmp_path, monkeypatch, isolated_home, capsys):
    parent = session.create(tmp_path, interactive=True)
    other = session.create(tmp_path, interactive=True)
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    assert cli.main(["tasks", "add", "fix", "Repair parser"]) == 2
    with session.locked(parent):
        assert cli.main(["tasks", "add", "fix", "Repair parser"]) == 0
        assert cli.main(["tasks", "add", "fix", "Repair parser"]) == 0
        assert cli.main(["tasks", "add", "fix", "Different title"]) == 2
        assert cli.main(["tasks", "set", "fix", "in_progress"]) == 0
        assert cli.main(["tasks", "set", "fix", "completed"]) == 0
        assert cli.main(["tasks", "list"]) == 0
    assert json.loads(capsys.readouterr().out.splitlines()[-1]) == [
        {"id": "fix", "title": "Repair parser", "status": "completed"}]
    assert taskboard.read(session.sessions_dir(), other.name) == []
    assert taskboard.read(session.sessions_dir(), parent.name)[0]["status"] == "completed"


def test_managed_prompt_has_exact_command_even_for_existing_session(tmp_path, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    agent = Agent(parent)
    agent.load_config()
    agent.load_prompt()
    assert session.tracking_command() + " delegate --task-id ID" in agent.prompt
    assert session.tracking_command() + " tasks set ID" in agent.prompt
    # Reopening does not duplicate the instruction.
    agent.load_prompt()
    assert agent.prompt.count("<threadcrest_work_tracking>") == 1


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_endpoint_scoped_and_no_provider(tmp_path, monkeypatch, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "review", "<script>Review</script>")
    client = Client(tmp_path)
    try:
        path = f"/api/sessions/{parent.name}/agents"
        code, data = client.request(path)
        assert code == 200 and data["tasks"][0]["title"] == "<script>Review</script>"
        assert not client.hub.controllers
        assert client.request(path, token=False)[0] == 403
        ticket = client.hub.issue_ticket(f"/api/sessions/{parent.name}/")
        assert client.request(path + "?ticket=" + ticket, token=False)[0] == 403
        (parent / "tasks.json").write_text("not json")
        assert client.request(path)[1]["tasks"] is None
    finally:
        client.close()


@pytest.mark.skipif(os.name == "nt" or not osutil.can_lock(), reason="nested Bash process contract")
def test_actual_harness_delegate_and_task_lifecycle(tmp_path, monkeypatch, isolated_home):
    monkeypatch.delenv("FREEHAND_SESSION", raising=False)
    monkeypatch.setenv("FREEHAND_NO_UPDATE_CHECK", "1")
    monkeypatch.setenv("PYTHONPATH", str(Path(__file__).resolve().parents[1] / "src"))
    reached, release = threading.Event(), threading.Event()
    own = shlex.quote(sys.executable) + " -m freehand"
    cmd = (f"{own} tasks add develop 'Implement feature' && "
           f"{own} delegate --task-id develop --model fake-child --effort low --prompt 'Implement it'")
    finish = f"{own} tasks set develop completed"

    def child_response(body):
        assert body["model"] == "fake-child"
        reached.set()
        assert release.wait(15)
        return [call("bash", 1, command="printf 'CHILD_ONLY_MARKER'; echo TEST_OK")]

    report = "Implemented and tested " + "x" * 5000 + "CHILD_REPORT_TAIL"
    fake = FakeResponses([[call("bash", 1, command=cmd)], child_response,
                          [say(report)], [call("bash", 2, command=finish)],
                          [say("Parent verified")]])
    session.write_settings({"api_base": fake.url, "auth": "none", "model": "fake-parent",
                            "model_catalog_url": None, "auto_titles": False})
    result = []
    worker = threading.Thread(target=lambda: result.append(cli.run_print("Parent task", tmp_path, {})), daemon=True)
    worker.start()
    try:
        assert reached.wait(20)
        root = session.sessions_dir()
        parent = next(d for d in root.iterdir() if not delegations.metadata(root, d.name).get("delegation"))
        rows = delegations.relations(parent.name)
        assert rows["running"] == 1 and rows["children"][0]["task_id"] == "develop"
        assert taskboard.read(root, parent.name)[0]["status"] == "in_progress"
    finally:
        release.set()
        worker.join(30)
        fake.close()
    assert result == [0]
    assert taskboard.read(root, parent.name)[0]["status"] == "completed"
    assert delegations.relations(parent.name)["children"][0]["status"] == "completed"
    assert len(fake.requests) == 5
    # The child sees its own command output; the parent receives only the bounded result, not its events.
    assert "CHILD_ONLY_MARKER" in json.dumps(fake.requests[2])
    assert "CHILD_ONLY_MARKER" not in json.dumps(fake.requests[3])
    assert "Implemented and tested" in json.dumps(fake.requests[3])
    assert "reasoning_tokens" in json.dumps(fake.requests[3])
    assert "CHILD_REPORT_TAIL" not in json.dumps(fake.requests[3])
    assert "summary_truncated" in json.dumps(fake.requests[3])
    child = delegations.relations(parent.name)["children"][0]["id"]
    assert report in (root / child / "log" / "result.md").read_text()


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_refuses_changed_connection(tmp_path, monkeypatch, isolated_home):
    session.write_settings({"api_base": "http://127.0.0.1:1", "auth": "none",
                            "model_catalog_url": None, "auto_titles": False})
    parent = session.create(tmp_path, interactive=True)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "x", "Task")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    with session.locked(parent):
        session.write_settings({"api_base": "http://127.0.0.1:2", "auth": "none", "model_catalog_url": None})
        assert cli.main(["delegate", "--task-id", "x", "--model", "worker", "--effort", "low",
                         "--prompt", "Never sent"]) == 2
    assert delegations.relations(parent.name)["total"] == 0
    assert taskboard.read(root, parent.name)[0]["status"] == "pending"


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_duplicate_active_child_is_rejected_and_completed_is_explicit(tmp_path, monkeypatch, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    a = session.create(tmp_path, interactive=False)
    b = session.create(tmp_path, interactive=False)
    root = session.sessions_dir()
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    taskboard.change(root, parent.name, "add", "x", "Task")
    with session.locked(parent):
        taskboard.register_child(root, parent.name, "x", a)
        with pytest.raises(ValueError, match="already working"):
            taskboard.register_child(root, parent.name, "x", b)
    state = a / ".state" / "meta.json"
    state.parent.mkdir(exist_ok=True)
    state.write_text(json.dumps({"status": "done"}))
    assert delegations.relations(parent.name)["children"][0]["status"] == "completed"
    assert taskboard.read(root, parent.name)[0]["status"] == "in_progress"


@pytest.mark.skipif(os.name == "nt", reason="symlink privileges differ")
def test_corrupt_or_linked_board_does_not_overwrite_external_file(tmp_path, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    outside = tmp_path / "outside.json"
    outside.write_text('{"tasks": []}')
    (parent / "tasks.json").symlink_to(outside)
    with pytest.raises(ValueError, match="Invalid task board"):
        taskboard.change(session.sessions_dir(), parent.name, "add", "x", "Task")
    assert outside.read_text() == '{"tasks": []}'


def test_compact_events_omit_output_but_preserve_stream_option():
    import io
    from freehand.ui import JsonEvents

    out = io.StringIO()
    compact = JsonEvents(out, compact=True)
    compact("stream", {})   # does not inspect or serialize activity
    compact("tool_end", {"name": "bash", "result": "secret-long-log"})
    compact.emit({"type": "result", "summary": "verified"})
    assert json.loads(out.getvalue()) == {"type": "result", "summary": "verified"}
    full = io.StringIO()
    JsonEvents(full)("tool_end", {"name": "bash", "result": "full-log"})
    assert json.loads(full.getvalue())["result"] == "full-log"
