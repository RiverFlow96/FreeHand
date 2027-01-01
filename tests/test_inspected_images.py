"""Show the model's real transcript image edits; no live model or extra inference."""
import base64
import hashlib
import json
import threading

import pytest

from fakes import FakeResponses, call, make_session, say
from freehand.control import history
from freehand.runtime import imagefiles
from freehand.runtime.agent import Agent
from test_anthropic_images import PNG, GIF
from test_runtime import IMAGE_INTO_TRANSCRIPT
import test_web_e2e as e2e

_serve_page = e2e._serve_page
chrome_page = e2e.chrome_page
from test_web_images import assert_fitted
from browser_ui import key


def test_model_view_is_immutable_and_journal_and_live_events_agree(tmp_path):
    srv = FakeResponses([[call("bash", 1, command=IMAGE_INTO_TRANSCRIPT)], [say("seen")]])
    try:
        h = make_session(tmp_path, srv.url, auth="none")
        original = tmp_path / "work" / "img.png"
        original.write_bytes(PNG)
        agent = Agent(h)
        agent.start()
        events = []
        agent.observer = lambda kind, data: events.append(data) if kind == "transcript_edit" else None
        assert agent.submit("Inspect the image")[0] == "replied"
        digest = hashlib.sha256(PNG).hexdigest()
        assert events[-1]["previews"] == [digest]
        assert [e["previews"] for e in history(h) if e["type"] == "context_edit"] == [[digest]]
        original.write_bytes(GIF)
        original.unlink()
        assert imagefiles.read_snapshot(h, digest) == PNG
        assert len(srv.requests) == 2
    finally:
        srv.close()


def test_snapshot_preview_only_accepts_supported_local_images(tmp_path):
    h = tmp_path / "session"
    h.mkdir()
    a = Agent(h)
    a.cfg["workdir"] = str(tmp_path)
    path = tmp_path / "pixel.png"
    path.write_bytes(PNG)
    digest = hashlib.sha256(PNG).hexdigest()
    assert imagefiles.preview_snapshot(a, str(path)) == digest
    assert imagefiles.preview_snapshot(a, path.as_uri()) == digest
    assert imagefiles.preview_snapshot(a, base64.b64encode(PNG).decode()) == digest
    assert imagefiles.preview_snapshot(a, "data:image/png;base64," + base64.b64encode(PNG).decode()) == digest
    assert imagefiles.preview_snapshot(a, "freehand-image:" + digest) == digest
    assert imagefiles.preview_snapshot(a, "https://example.test/remote.jpg") is None
    assert imagefiles.preview_snapshot(a, "data:image/png;base64,AAAA") is None
    assert imagefiles.preview_snapshot(a, "missing.png") is None
    assert len(list((h / "image-blobs").iterdir())) == 1
    a.cfg["image_max_bytes"] = 10
    assert imagefiles.preview_snapshot(a, str(path)) is None
    with pytest.raises(ValueError):
        imagefiles.read_snapshot(h, "../secret")
    (h / "image-blobs" / digest).write_bytes(GIF)
    with pytest.raises(ValueError):
        imagefiles.read_snapshot(h, digest)


def test_real_browser_inspected_image_appears_before_model_finishes(tmp_path, isolated_home, chrome_page):
    # Actual shell edit -> journal event -> SSE -> authenticated snapshot -> DOM, not a fabricated UI event.
    gate = threading.Event()
    def finish(body):
        assert gate.wait(25)
        return [say("Finished inspecting")]
    srv = FakeResponses([[call("bash", 1, command=IMAGE_INTO_TRANSCRIPT, description="Inspect sprite")], finish])
    (tmp_path / "img.png").write_bytes(PNG)
    page = chrome_page
    httpd = _serve_page(tmp_path, srv, page)
    hub = httpd.RequestHandlerClass.hub
    try:
        c = hub.create(tmp_path)
        sid = c.dir.name
        page.eval(f"void openSession({json.dumps(sid)})")
        page.wait_for("Boolean(view.session && view.stream && view.assetTicket)")
        c.send("Inspect the sprite")
        page.wait_for("Boolean(log.querySelector('.model-pictures img')?.naturalWidth)", timeout=20)
        assert page.eval("view.state.busy && log.querySelector('.model-pictures img').checkVisibility()")
        assert page.eval("!log.querySelector('.model-pictures').closest('details')")
        for width, height in [(1280, 860), (450, 720)]:
            page.set_viewport(width, height)
            assert page.eval("log.querySelector('.model-pictures img').getBoundingClientRect().right <= innerWidth")
        page.eval("log.querySelector('.model-pictures img').focus()")
        key(page, "Enter")
        assert_fitted(page)
        key(page, "Escape")
        gate.set()
        page.wait_for("!view.state.busy && log.textContent.includes('Finished inspecting')")
        assert page.eval("log.querySelectorAll('.model-pictures img').length === 1")
        assert page.eval("log.querySelector('.model-pictures img').checkVisibility()")
        # Reopening the session replays the image without issuing another model request.
        page.eval(f"void openSession({json.dumps(sid)})")
        page.wait_for("Boolean(log.querySelector('.model-pictures img')?.naturalWidth)")
        assert page.eval("log.querySelectorAll('.model-pictures img').length === 1")
        assert len(srv.requests) == 2
        assert not page.exceptions
    finally:
        gate.set()
        httpd.shutdown()
        httpd.server_close()
        srv.close()


def test_snapshot_endpoint_requires_session_authentication_and_rejects_tampering(tmp_path, isolated_home):
    from test_server import Client
    from freehand import session
    session.set_trust(tmp_path, True)
    client = Client(tmp_path)
    try:
        c = client.hub.create(tmp_path)
        folder = c.dir / "image-blobs"
        folder.mkdir(exist_ok=True)
        digest = hashlib.sha256(PNG).hexdigest()
        (folder / digest).write_bytes(PNG)
        url = f"/api/sessions/{c.dir.name}/viewed-images/{digest}"
        assert client.request(url, token=False)[0] == 403
        headers, raw = client.raw(url)
        assert headers["Content-Type"] == "image/png" and raw == PNG
        other = client.hub.create(tmp_path)
        assert client.request(f"/api/sessions/{other.dir.name}/viewed-images/{digest}")[0] == 404
        (folder / digest).write_bytes(GIF)
        assert client.request(url)[0] == 404
        (folder / digest).unlink()
        original = tmp_path / "original.png"
        original.write_bytes(PNG)
        (folder / digest).symlink_to(original)
        assert client.request(url)[0] == 404
    finally:
        client.close()
