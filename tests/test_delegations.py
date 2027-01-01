"""Real session metadata and fake-model launches; no external provider calls."""
from __future__ import annotations

import json
import os
import shlex
import sys
import threading
from pathlib import Path

import pytest

from fakes import FakeResponses, call, say
from freehand import cli, delegations, session
from freehand.runtime import osutil
from test_server import Client


def record(parent, child, monkeypatch, task="Review source"):
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    with session.locked(parent):
        assert delegations.register(child, task)
    monkeypatch.delenv("FREEHAND_SESSION")


def status(child, value):
    path = child / ".state" / "meta.json"
    path.parent.mkdir(exist_ok=True)
    path.write_text(json.dumps({"status": value, "model_calls": 2}))


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_direct_relationships_and_status(tmp_path, monkeypatch, isolated_home):
    root = session.create(tmp_path, interactive=True)
    a = session.create(tmp_path, interactive=False, overrides={"model": "worker-a", "reasoning_effort": "low"})
    b = session.create(tmp_path, interactive=False, overrides={"model": "worker-b"})
    grandchild = session.create(tmp_path, interactive=False)
    unrelated = session.create(tmp_path, interactive=False)
    record(root, a, monkeypatch, "<script> Review code")
    record(root, b, monkeypatch)
    record(a, grandchild, monkeypatch)
    status(a, "done")
    status(b, "running")
    status(grandchild, "error")
    with session.locked(b):
        rows = delegations.relations(root.name)
        assert rows["running"] == 1 and rows["total"] == 2
        assert rows["children"][0]["id"] == b.name
        assert rows["children"][0]["status"] == "running"
    rows = delegations.relations(root.name)
    by_id = {row["id"]: row for row in rows["children"]}
    assert set(by_id) == {a.name, b.name}
    assert by_id[a.name]["title"] == "<script> Review code"
    assert by_id[a.name]["launch_model"] == "worker-a"
    assert by_id[a.name]["launch_effort"] == "low"
    assert by_id[a.name]["status"] == "completed"
    assert by_id[b.name]["status"] == "interrupted"  # stale running metadata after process death
    assert delegations.relations(a.name)["parent"]["id"] == root.name
    assert delegations.relations(a.name)["children"][0]["id"] == grandchild.name
    assert delegations.relations(a.name)["children"][0]["status"] == "failed"
    assert delegations.relations(unrelated.name)["total"] == 0
    assert delegations.relations(unrelated.name)["parent"] is None


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_cannot_reparent_link_or_use_inactive_or_external_parent(tmp_path, monkeypatch, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    other = session.create(tmp_path, interactive=True)
    child = session.create(tmp_path, interactive=False)
    monkeypatch.setenv("FREEHAND_SESSION", str(parent))
    assert not delegations.register(child, "not active")
    monkeypatch.setenv("FREEHAND_SESSION", str(tmp_path))
    assert not delegations.register(child, "external")
    record(parent, child, monkeypatch)
    monkeypatch.setenv("FREEHAND_SESSION", str(other))
    with session.locked(other):
        assert not delegations.register(child, "not reparented")
    assert delegations.relations(child.name)["parent"]["id"] == parent.name
    assert delegations.relations("../") is None
    assert delegations.relations("missing") is None


@pytest.mark.skipif(os.name == "nt", reason="symlink privileges differ on Windows")
def test_symlinks_and_oversized_untrusted_metadata_are_not_followed(tmp_path, monkeypatch, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    external = tmp_path / "external"
    external.mkdir()
    (external / "session.json").write_text(json.dumps({"id": "outside", "delegation": {"parent": parent.name}}))
    (session.sessions_dir() / "outside").symlink_to(external, target_is_directory=True)
    link = session.sessions_dir() / "metadata-link"
    link.mkdir()
    (link / "session.json").symlink_to(external / "session.json")
    oversized = session.sessions_dir() / "too-big"
    oversized.mkdir()
    (oversized / "session.json").write_text(" " * (delegations.METADATA_LIMIT + 1))
    assert delegations.relations(parent.name)["total"] == 0
    assert not delegations.metadata(session.sessions_dir(), "outside")
    assert not delegations.metadata(session.sessions_dir(), "metadata-link")
    monkeypatch.setenv("FREEHAND_SESSION", str(session.sessions_dir() / "outside"))
    assert delegations.active_parent(session.sessions_dir()) is None


@pytest.mark.skipif(not osutil.can_lock(), reason="runtime leases unavailable")
def test_read_only_api_and_ticket_isolation(tmp_path, monkeypatch, isolated_home):
    parent = session.create(tmp_path, interactive=True)
    child = session.create(tmp_path, interactive=False, overrides={"api_key_env": "EXAMPLE_SECRET"})
    record(parent, child, monkeypatch)
    status(child, "done")
    client = Client(tmp_path)
    try:
        path = f"/api/sessions/{parent.name}/agents"
        code, data = client.request(path)
        assert code == 200 and data["children"][0]["id"] == child.name
        assert "EXAMPLE_SECRET" not in json.dumps(data)
        assert not client.hub.controllers  # polling does not instantiate a model controller
        ticket = client.hub.issue_ticket(f"/api/sessions/{parent.name}/")
        assert client.request(path + "?ticket=" + ticket, token=False)[0] == 403
        assert client.request(path, token=False)[0] == 403
        assert client.request("/api/sessions/not-real/agents")[0] == 404
    finally:
        client.close()


@pytest.mark.skipif(os.name == "nt" or not osutil.can_lock(), reason="nested Bash process contract")
def test_actual_parent_launches_model_specific_child_and_tracks_live_progress(tmp_path, monkeypatch, isolated_home):
    # Child and parent each use only the local fake API. The child is held at its first call to observe its lease.
    monkeypatch.delenv("FREEHAND_SESSION", raising=False)
    reached, release = threading.Event(), threading.Event()

    def child_response(body):
        assert body["model"] == "fake-child"
        reached.set()
        assert release.wait(15)
        return [say("Child done")]

    command = f"{shlex.quote(sys.executable)} -m freehand --model fake-child --effort low -p 'Review code' --json"
    fake = FakeResponses([[call("bash", 1, command=command)], child_response, [say("Parent done")]])
    session.write_settings({"api_base": fake.url, "auth": "none", "model": "fake-parent",
                            "model_catalog_url": None, "auto_titles": False})
    monkeypatch.setenv("FREEHAND_NO_UPDATE_CHECK", "1")
    # Export an absolute module path as the shell may cd to the project.
    src = Path(__file__).resolve().parents[1] / "src"
    monkeypatch.setenv("PYTHONPATH", str(src))
    outs = []
    runner = threading.Thread(target=lambda: outs.append(cli.run_print("Parent task", tmp_path, {})), daemon=True)
    runner.start()
    try:
        assert reached.wait(20)
        items = list(session.sessions_dir().iterdir())
        parents = [d for d in items if not delegations.metadata(session.sessions_dir(), d.name).get("delegation")]
        assert len(parents) == 1
        parent = parents[0]
        data = delegations.relations(parent.name)
        assert data["running"] == 1 and data["total"] == 1
        assert data["children"][0]["launch_model"] == "fake-child"
        assert data["children"][0]["launch_effort"] == "low"
        child = data["children"][0]["id"]
        assert delegations.relations(child)["parent"]["id"] == parent.name
    finally:
        release.set()
        runner.join(30)
        fake.close()
    assert outs == [0]
    assert delegations.relations(parent.name)["children"][0]["status"] == "completed"
    assert len(fake.requests) == 3

