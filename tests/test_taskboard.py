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
    assert "native update_plan tool" in agent.prompt
    assert "tasks set ID" not in agent.prompt
    assert "update_plan" in [tool["name"] for tool in agent.tools]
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


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_worker_resume_same_session_and_incremental_usage(tmp_path, monkeypatch, isolated_home, capsys):
    monkeypatch.delenv("FREEHAND_SESSION", raising=False)
    monkeypatch.setenv("FREEHAND_NO_UPDATE_CHECK", "1")
    fake = FakeResponses([[say("First implementation")], [say("Correction verified")]])
    session.write_settings({"api_base": fake.url, "auth": "none", "model": "fake-parent",
                            "model_catalog_url": None, "auto_titles": False})
    parent = session.create(tmp_path, interactive=True)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "work", "Implement feature")
    taskboard.change(root, parent.name, "add", "other", "Independent task")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    monkeypatch.chdir(tmp_path)
    cmd = ["delegate", "--task-id", "work", "--model", "fake-child", "--effort", "low",
           "--prompt", "Implement carefully"]
    try:
        with session.locked(parent):
            assert cli.main(cmd) == 0
            initial = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
            assert initial[0]["type"] == "session"
            result = initial[-1]
            child = initial[0]["id"]
            initial_report = Path(result["result_path"])
            assert "First implementation" in initial_report.read_text()
            assert result["run_usage"]["model_calls"] == result["usage"]["model_calls"] == 1
            assert cli.main(cmd) == 2  # never spawn a second worker for the same job
            assert "already has a worker" in capsys.readouterr().out
            assert cli.main(cmd + ["--resume", child[:8]]) == 2
            capsys.readouterr()
            assert cli.main(cmd + ["--resume", child, "--effort", "high"]) == 2
            capsys.readouterr()
            assert cli.main(cmd + ["--resume", child, "--task-id", "other"]) == 2
            capsys.readouterr()
            with taskboard.worker_lock(root, parent.name):
                assert cli.main(cmd + ["--resume", child]) == 2
                assert "already in progress" in capsys.readouterr().out
            assert len(fake.requests) == 1
            config = root / child / "config.json"
            saved = config.read_text()
            cfg = json.loads(saved)
            config.write_text(json.dumps({**cfg, "service_tier": "fast"}))
            assert cli.main(cmd + ["--resume", child]) == 2
            assert "Standard speed changed" in capsys.readouterr().out
            config.write_text(json.dumps({**cfg, "api_base": "http://127.0.0.1:1"}))
            assert cli.main(cmd + ["--resume", child]) == 2
            assert "connection changed" in capsys.readouterr().out
            config.write_text(saved)
            assert len(fake.requests) == 1
            assert cli.main(cmd + ["--resume", child, "--prompt", "Fix the acceptance criterion"]) == 0
            resumed = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
            assert resumed[0]["id"] == child and resumed[0]["resumed"]
            last = resumed[-1]
            assert last["usage"]["model_calls"] == 2 and last["run_usage"]["model_calls"] == 1
            assert last["run_usage"]["input_tokens"] == last["usage"]["input_tokens"] - result["usage"]["input_tokens"]
            assert last["run_usage"]["output_tokens"] == last["usage"]["output_tokens"] - result["usage"]["output_tokens"]
            for key in ("cached_tokens", "reasoning_tokens"):
                assert last["run_usage"][key] == last["usage"][key] - result["usage"][key]
            assert "Correction verified" in Path(last["result_path"]).read_text()
            assert last["result_path"] != str(initial_report)
            assert "First implementation" in initial_report.read_text()
            assert len(fake.requests) == 2
            assert delegations.relations(parent.name)["total"] == 1
            assert taskboard.read(root, parent.name)[0]["status"] == "in_progress"
            taskboard.change(root, parent.name, "set", "work", "completed")
            assert cli.main(cmd + ["--resume", child]) == 2
            assert len(fake.requests) == 2
    finally:
        fake.close()


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_single_worker_guard_across_tasks_and_nested_refusal(tmp_path, monkeypatch, isolated_home, capsys):
    parent = session.create(tmp_path, interactive=True)
    child = session.create(tmp_path, interactive=False)
    other = session.create(tmp_path, interactive=False)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "develop", "Implement")
    taskboard.change(root, parent.name, "add", "review", "Review")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    with session.locked(parent):
        taskboard.register_child(root, parent.name, "develop", child)
        with pytest.raises(ValueError, match="already working"):
            taskboard.register_child(root, parent.name, "review", other)
        # The worker receives a role-specific note without any command for launching more workers.
        agent = Agent(child)
        agent.load_config()
        agent.load_prompt()
        assert "implementation worker" in agent.prompt
        assert "delegate --task-id" not in agent.prompt
        monkeypatch.setenv("FREEHAND_SESSION", str(child))
        with session.locked(child):
            assert cli.main(["delegate", "--task-id", "nested", "--model", "fake", "--effort", "low",
                             "--prompt", "Do it"]) == 2
            assert "not launch more agents" in capsys.readouterr().out
    assert delegations.relations(parent.name)["total"] == 1


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
@pytest.mark.parametrize("mode", ["auto", "chatgpt"])
def test_plan_worker_uses_same_account_and_repairs_legacy_resume(tmp_path, monkeypatch, isolated_home, capsys, mode):
    import time
    from freehand.runtime import auth, providers

    # Only synthetic local credentials. Intercept the provider before any network request.
    store = auth.Store()
    store.save({"active": "alice", "accounts": {
        subject: {"subject": subject, "client_id": "fixture", "access_token": "fake-" + subject,
                  "refresh_token": "fixture-refresh", "expires_at": time.time() + 3600, "plan_usage": True}
        for subject in ("alice", "bob")
    }})
    settings = {"auth": mode, "provider": providers.RESPONSES,
                "api_base": providers.Responses.api_base, "model": "fake-parent",
                "model_catalog_url": None, "auto_titles": False}
    if mode == "chatgpt":
        settings["chatgpt_account"] = "alice"
    session.write_settings(settings)
    parent = session.create(tmp_path, interactive=True)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "work", "Implement feature")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    monkeypatch.setenv("FREEHAND_NO_UPDATE_CHECK", "1")
    monkeypatch.chdir(tmp_path)
    calls = []

    def fake_send(self, agent, token, kind):
        assert agent.cfg["auth"] == "chatgpt"
        assert agent.cfg["chatgpt_account"] == "alice"
        assert agent.cfg["api_base"] == providers.Responses.api_base
        assert not agent.cfg["gateway"]
        assert kind == "chatgpt" and token == "fake-alice"
        calls.append(agent.h.name)
        return {"id": "fixture", "status": "completed", "model": "fake-child",
                "output": [say("Verified fixture")], "usage": {"input_tokens": 10, "output_tokens": 5}}

    monkeypatch.setattr(providers.Responses, "send", fake_send)
    cmd = ["delegate", "--task-id", "work", "--model", "fake-child", "--effort", "low",
           "--prompt", "Implement carefully"]
    parent_config = (parent / "config.json").read_text()
    with session.locked(parent):
        assert cli.main(cmd) == 0
        result = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
        child = result[0]["id"]
        assert calls == [child]
        path = root / child / "config.json"
        cfg = json.loads(path.read_text())
        assert cfg["auth"] == "chatgpt" and cfg["chatgpt_account"] == "alice"
        resume = cmd + ["--resume", child]
        # Reproduce the exact old invalid account + auth=auto combination.
        legacy = {**cfg, "auth": "auto"}
        session._atomic_write_json(path, legacy)
        worker = Agent(root / child)
        worker.load_config()
        with pytest.raises(auth.AuthError, match="official Responses endpoint"):
            worker.credentials()
        # A change of destination, account or requested effort must not be repaired or sent.
        for bad in ({**legacy, "api_base": "https://gateway.invalid/v1"},
                    {**legacy, "gateway": {"api_base": "https://gateway.invalid/v1"}},
                    {**legacy, "chatgpt_account": "bob"}):
            session._atomic_write_json(path, bad)
            assert cli.main(resume) == 2
            assert json.loads(path.read_text()) == bad
            capsys.readouterr()
        session._atomic_write_json(path, legacy)
        assert cli.main(resume + ["--effort", "high"]) == 2
        assert json.loads(path.read_text()) == legacy
        capsys.readouterr()
        if mode == "auto":
            data = store.load()
            data["active"] = "bob"
            store.save(data)
            assert cli.main(resume) == 2
            assert json.loads(path.read_text()) == legacy
            capsys.readouterr()
            data["active"] = "alice"
            store.save(data)
        assert calls == [child]
        assert cli.main(resume) == 0
        resumed = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
        assert resumed[0]["id"] == child and resumed[0]["resumed"]
        assert json.loads(path.read_text()) == cfg
        assert calls == [child, child]
        assert delegations.relations(parent.name)["total"] == 1
        assert (parent / "config.json").read_text() == parent_config
        assert session.load_settings()["auth"] == mode


@pytest.mark.skipif(os.name == "nt" or not osutil.can_lock(), reason="nested Bash process contract")
@pytest.mark.parametrize("yield_state", ["blocked", "needs_feedback"])
def test_worker_report_yields_without_an_extra_model_call_and_resumes(
        tmp_path, monkeypatch, isolated_home, capsys, yield_state):
    monkeypatch.setenv("FREEHAND_NO_UPDATE_CHECK", "1")
    monkeypatch.setenv("PYTHONPATH", str(Path(__file__).resolve().parents[1] / "src"))
    monkeypatch.chdir(tmp_path)
    own = session.tracking_command()
    fake = FakeResponses([[call("bash", 1, command=f"{own} tasks report working 'Tests are ready'")],
                          [call("bash", 1, command=f"{own} tasks report {yield_state} 'Need decision on reward cap'")],
                          [say("Completed after feedback")]])
    session.write_settings({"api_base": fake.url, "auth": "none", "model": "fake-parent",
                            "model_catalog_url": None, "auto_titles": False})
    parent = session.create(tmp_path, interactive=True)
    root = session.sessions_dir()
    taskboard.change(root, parent.name, "add", "work", "Implement feature")
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    cmd = ["delegate", "--task-id", "work", "--model", "fake-child", "--effort", "low",
           "--prompt", "Implement carefully"]
    try:
        with session.locked(parent):
            assert cli.main(["tasks", "report", "working", "Not a child"]) == 2
            capsys.readouterr()
            assert cli.main(cmd) == 1
            events = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
            child = events[0]["id"]
            assert events[-1]["status"] == yield_state
            assert events[-1]["summary"] == "Need decision on reward cap"
            assert events[-1]["run_usage"]["model_calls"] == 2
            assert len(fake.requests) == 2  # no third worker request to announce the blocker
            row = delegations.relations(parent.name)["children"][0]
            assert row["status"] == yield_state
            assert row["progress"]["state"] == yield_state
            assert row["progress"]["detail"] == "Need decision on reward cap"
            assert row["last_activity"] >= row["progress"]["updated_at"]
            assert taskboard.worker_report(root, child)["state"] == yield_state
            assert taskboard.read(root, parent.name)[0]["status"] == "blocked"
            assert cli.main(cmd + ["--resume", child, "--prompt", "Use the agreed cap"]) == 0
            events = [json.loads(x) for x in capsys.readouterr().out.splitlines()]
            assert events[0]["id"] == child
            assert events[-1]["run_usage"]["model_calls"] == 1
            assert len(fake.requests) == 3
            row = delegations.relations(parent.name)["children"][0]
            assert row["status"] == "idle"
            assert row["progress"]["state"] == "working"
    finally:
        fake.close()
