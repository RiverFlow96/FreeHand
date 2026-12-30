"""Exercise the pinned native text actor, including restart, without real credentials."""
import http.client
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time
import unittest
from urllib.parse import parse_qs, urlsplit

import auth_contract as auth
import tls_contract as tls
from contract import BIN
from provider_contract import msg, ready, sse


class BoundAgentContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tls.TLSContract.setUpClass()
        cls.ca = tls.TLSContract.ca
        cls.certs = tls.TLSContract.d

    @classmethod
    def tearDownClass(cls):
        tls.TLSContract.tearDownClass()

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="freehand-bound-fixture-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.state = self.root / "state"
        self.auth = self.root / "auth"
        self.home = self.root / "unused"
        for d in (self.state, self.auth, self.home):
            d.mkdir(mode=0o700)
        self.addCleanup(lambda: self.assertEqual(list(self.home.iterdir()), []))
        self.env = {"HOME": str(self.home), "USERPROFILE": str(self.home),
                    "FREEHAND_HOME": str(self.home), "PATH": "", "LANG": "C.UTF-8",
                    "OPENAI_API_KEY": "NEVER-SEND"}
        self.before = auth.state(True)
        p = subprocess.run([BIN, "auth-lab-init", str(self.auth)], input=json.dumps(self.before),
                           capture_output=True, text=True, env=self.env, timeout=10)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.config = {"provider": "openai-responses", "auth": "chatgpt",
                       "chatgpt_account": "alice", "model": "offline-fixture",
                       "active_connection": "alice-profile", "connections": {
                           "alice-profile": {"name": "Alice", "config": {"provider": "openai-responses", "auth": "chatgpt", "chatgpt_account": "alice", "model": "offline-fixture", "api_base": auth.OFFICIAL}},
                           "bob-profile": {"name": "Bob", "config": {
                               "provider": "openai-responses", "auth": "chatgpt", "api_base": auth.OFFICIAL, "chatgpt_account": "bob", "model": "offline-fixture"}}}}
        self.write_config(self.config)
        self.output = [msg("synthetic bound answer")]
        self.peer = self.server(lambda h: tls.send(h, sse(ready(self.output))))
        self.refresh = self.server(lambda h: tls.send(h, json.dumps(auth.rotated()).encode(),
                                                     ctype="application/json"))
        self.spec = {"approved_origin": auth.ORIGIN, "provider_base": self.peer.origin + "/v1",
                     "provider_origin": self.peer.origin, "refresh_base": self.refresh.origin,
                     "refresh_origin": self.refresh.origin, "ca_pem": self.ca,
                     "selection": {"connection_id": "bob-profile"}}
        self.proc = None
        self.addCleanup(self.stop)

    def server(self, fn):
        server = tls.TLSFixture(fn, self.certs / "server.pem", self.certs / "server.key")
        self.addCleanup(server.close)
        return server

    def write_config(self, data):
        path = self.auth / "config.json"
        path.write_text(json.dumps(data))
        path.chmod(0o600)

    def start(self):
        self.proc = subprocess.Popen([BIN, "web-bound-fixture", str(self.state), str(self.auth)],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     text=True, env=self.env, cwd=self.home)
        self.proc.stdin.write(json.dumps(self.spec))
        self.proc.stdin.close()
        self.proc.stdin = None
        self.assertTrue(select.select([self.proc.stdout], [], [], 8)[0], "server did not start")
        url = urlsplit(self.proc.stdout.readline().strip())
        if url.hostname != "127.0.0.1":
            self.fail("server rejected fixture: " + self.proc.stderr.read())
        self.port, self.token = url.port, parse_qs(url.query)["token"][0]

    def stop(self):
        if self.proc is not None:
            if self.proc.poll() is None:
                self.proc.terminate()
            self.proc.communicate(timeout=5)
            self.proc = None

    def request(self, path, body=None, expected=200):
        con = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            con.request("GET" if body is None else "POST", path,
                        None if body is None else json.dumps(body),
                        {"Authorization": "Bearer " + self.token, "Content-Type": "application/json"})
            response = con.getresponse()
            data = response.read()
            self.assertEqual(response.status, expected, data)
            return json.loads(data)
        finally:
            con.close()

    def idle(self, sid):
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            page = self.request(f"/api/sessions/{sid}")
            if not page["state"]["busy"]:
                return page
            time.sleep(.025)
        self.fail("bound turn remained busy")

    def test_pinned_actor_refresh_restart_and_conversation(self):
        self.start()
        overview = self.request("/api/state")
        self.assertEqual(overview["native_bound_mode"], "fixture")
        self.assertEqual(overview["chatgpt_account"], "bob")
        self.assertIn("TEST", overview["service"])
        self.assertEqual(self.request("/api/models")["models"], ["offline-fixture"])
        self.assertFalse(self.peer.requests or self.refresh.requests)
        sid = self.request("/api/sessions", {"project": None, "no_project": True})["id"]
        self.request(f"/api/sessions/{sid}/message", {"text": "first turn", "mode": "steer", "images": []})
        page = self.idle(sid)
        self.assertIn("synthetic bound answer", str(page["history"]))
        self.assertEqual(page["state"]["chatgpt_account"], "bob")
        self.assertEqual(self.refresh.requests[0][2]["refresh_token"], "fixture-refresh-b")
        self.assertEqual(self.peer.requests[0][1]["authorization"], "Bearer fixture-new-access-b")
        wire = self.peer.requests[0][2]
        self.assertEqual(wire["model"], "offline-fixture")
        self.assertFalse(wire.get("tools"))
        self.assertFalse(wire.get("parallel_tool_calls"))
        self.assertEqual(wire["reasoning"]["effort"], overview["reasoning_effort"])
        current = json.loads((self.auth / "auth.json").read_text())
        self.assertEqual(current["accounts"]["alice"], self.before["accounts"]["alice"])
        self.assertEqual(current["active"], "alice")
        # Switching the saved app profile must not redirect an already-open actor.
        changed = dict(self.config, active_connection="alice-profile", connections={
            **self.config["connections"], "bob-profile": {"name": "Bob", "config": {"chatgpt_account": "alice"}}})
        self.write_config(changed)
        self.output = [msg("followup on same account")]
        self.request(f"/api/sessions/{sid}/message", {"text": "second turn", "mode": "steer"})
        self.assertIn("followup on same account", str(self.idle(sid)["history"]))
        self.assertEqual([r[1]["authorization"] for r in self.peer.requests],
                         ["Bearer fixture-new-access-b"] * 2)
        self.assertEqual(len(self.refresh.requests), 1)
        self.assertIn("first turn", str(self.peer.requests[-1][2]["input"]))
        self.stop()
        self.write_config(self.config)
        self.start()
        self.assertIn("followup on same account", str(self.idle(sid)["history"]))
        self.assertEqual(len(self.peer.requests), 2)

    def test_override_and_unauthorized_tool_are_rejected(self):
        self.start()
        for body in ({"model": "other"}, {"chatgpt_account": "alice"},
                     {"connection": "alice-profile"}, {"cwd": "/tmp"}, {"operator_approved": True}):
            self.request("/api/sessions", body, 403)
        sid = self.request("/api/sessions", {})["id"]
        for body in ({"operator_approved": True}, {"model": "override"}, {"mode": "queue"}):
            self.request(f"/api/sessions/{sid}/message", {"text": "denied", **body}, 403)
        self.assertFalse(self.peer.requests or self.refresh.requests)
        self.output = [{"type": "function_call", "id": "fc1", "call_id": "bad",
                        "name": "fixture_echo", "arguments": '{"text":"must not run"}', "status": "completed"}]
        self.request(f"/api/sessions/{sid}/message", {"text": "tool rejection"})
        page = self.idle(sid)
        self.assertEqual(len(self.peer.requests), 1)
        self.assertFalse(any(e["type"] == "tool" for e in page["history"]))
        self.assertEqual(page["history"][-1]["status"], "error")

    @unittest.skipUnless(os.name == "posix", "Unix file identity")
    def test_hardlinked_transcript_cannot_be_sent(self):
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        transcript = self.state / "sessions" / sid / "transcript.json"
        alias = self.root / "outside-copy.json"
        os.link(transcript, alias)
        before = alias.read_bytes()
        con = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            con.request("POST", f"/api/sessions/{sid}/message", json.dumps({"text": "never send"}),
                        {"Authorization": "Bearer " + self.token, "Content-Type": "application/json"})
            response = con.getresponse()
            self.assertGreaterEqual(response.status, 400, response.read())
        finally:
            con.close()
        self.assertEqual(alias.read_bytes(), before)
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def rejects(self, args, spec=None):
        r = subprocess.run([BIN, *args], input=json.dumps(spec) if spec else "", env=self.env,
                           cwd=self.home, text=True, capture_output=True, timeout=8)
        self.assertNotEqual(r.returncode, 0)
        self.assertNotIn("http://127.0.0.1:", r.stdout)

    def test_startup_mode_and_directory_isolation(self):
        self.rejects(["web-connected-text", str(self.state), str(self.auth), auth.ORIGIN, "bob-profile"])
        self.rejects(["web-connected-text", str(self.state), str(self.auth), auth.ORIGIN,
                      "bob-profile", "--operator-approved-live"])
        self.rejects(["web-bound-fixture", str(self.auth), str(self.auth)], self.spec)
        nested = self.auth / "nested"
        nested.mkdir(mode=0o700)
        self.rejects(["web-bound-fixture", str(nested), str(self.auth)], self.spec)
        self.rejects(["web-bound-fixture", str(self.state), str(self.auth)],
                     dict(self.spec, provider_origin="https://example.invalid"))
        self.start()
        self.stop()
        self.rejects(["web-lab", str(self.state)])
        self.rejects(["web-bound-fixture", str(self.state), str(self.auth)],
                     dict(self.spec, selection={"connection_id": "alice-profile"}))
        self.assertFalse(self.peer.requests or self.refresh.requests)

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"), "desktop executable not supplied")
    def test_actual_desktop_bound_headless(self):
        spec_path = self.root / "spec.json"
        spec_path.write_text(json.dumps(self.spec))
        env = dict(self.env, LD_LIBRARY_PATH=os.environ.get("FREEHAND_TAURI_LIBS", ""))
        r = subprocess.run([os.environ["FREEHAND_TAURI_BIN"], "--bound-fixture", str(self.state),
                            str(self.auth), str(spec_path), "--headless-check"],
                           env=env, cwd=self.home, capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("bound synthetic TLS agent", r.stdout)
        self.assertEqual(len(self.peer.requests), 1)
        self.assertEqual(self.peer.requests[0][1]["authorization"], "Bearer fixture-new-access-b")
