"""Exercise the pinned native text actor, including restart, without real credentials."""
import http.client
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import tempfile
import threading
import time
import uuid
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
        self.handler = lambda h: tls.send(h, sse(ready(self.output)))
        self.release = threading.Event()
        self.addCleanup(self.release.set)
        self.peer = self.server(lambda h: self.handler(h))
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
        self.assertEqual(page["state"]["native_bound_usage"], {
            "observed_responses": 1, "usage_reported": 1, "input_tokens": 123,
            "cached_input_tokens": 100, "output_tokens": 13, "reasoning_tokens": 5})
        self.assertEqual(page["state"]["model_calls"], 0)  # synthetic
        self.assertEqual(self.refresh.requests[0][2]["refresh_token"], "fixture-refresh-b")
        self.assertEqual(self.peer.requests[0][1]["authorization"], "Bearer fixture-new-access-b")
        wire = self.peer.requests[0][2]
        self.assertEqual(wire["model"], "offline-fixture")
        self.assertFalse(wire.get("tools"))
        self.assertFalse(wire.get("parallel_tool_calls"))
        affinity = wire["prompt_cache_key"]
        self.assertEqual(uuid.UUID(hex=affinity).version, 4)
        self.assertEqual(self.peer.requests[0][1]["session_id"], str(uuid.UUID(hex=affinity)))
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
        self.assertEqual(self.peer.requests[-1][2]["prompt_cache_key"], affinity)
        self.assertIn("first turn", str(self.peer.requests[-1][2]["input"]))
        self.stop()
        self.write_config(self.config)
        self.start()
        reopened = self.idle(sid)
        self.assertIn("followup on same account", str(reopened["history"]))
        self.assertEqual(reopened["state"]["native_bound_usage"]["observed_responses"], 2)
        self.assertEqual(reopened["state"]["native_bound_usage"]["input_tokens"], 246)
        self.assertEqual(len(self.peer.requests), 2)
        self.request(f"/api/sessions/{sid}/message", {"text": "after restart"})
        self.idle(sid)
        self.assertEqual(self.peer.requests[-1][2]["prompt_cache_key"], affinity)
        second_sid = self.request("/api/sessions", {})["id"]
        self.request(f"/api/sessions/{second_sid}/message", {"text": "separate conversation"})
        self.idle(second_sid)
        self.assertNotEqual(self.peer.requests[-1][2]["prompt_cache_key"], affinity)

    def stream(self, sid, after=0):
        ticket = self.request(f"/api/sessions/{sid}")["asset_ticket"]
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        conn.request("GET", f"/api/sessions/{sid}/events?after={after}&ticket={ticket}")
        r = conn.getresponse()
        self.assertEqual(r.status, 200)
        def event():
            cursor = r.readline().decode().strip()
            line = r.readline()
            self.assertTrue(line.startswith(b"data: "), line)
            self.assertEqual(r.readline(), b"\n")
            ev = json.loads(line[6:])
            self.assertEqual(int(cursor[4:]), ev["seq"])
            return ev
        return conn, event

    @staticmethod
    def delta(text):
        return {"type": "response.output_text.delta", "delta": text}

    def gated(self, h, first, suffix, final):
        a = b"".join(sse(x) for x in first)
        b = b"".join(sse(x) for x in suffix + [ready([msg(final)])])
        h.send_response(200)
        h.send_header("Content-Type", "text/event-stream")
        h.send_header("Content-Length", str(len(a) + len(b)))
        h.end_headers()
        h.wfile.write(a)
        h.wfile.flush()
        self.release.wait(5)
        h.wfile.write(b)
        h.wfile.flush()

    def wait_preview(self, sid, expected):
        deadline = time.monotonic() + 4
        while time.monotonic() < deadline:
            page = self.request(f"/api/sessions/{sid}")
            if page["native_preview"] == expected:
                return page
            time.sleep(.02)
        self.fail(f"did not observe preview {expected!r}")

    def test_bound_stream_is_transient_and_committed_once(self):
        self.handler = lambda h: self.gated(h, [
            self.delta("Hola 🦀"),
            {"type": "response.reasoning_summary_text.delta", "delta": "private reasoning"},
        ], [self.delta(" mundo")], "Hola 🦀 mundo")
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        c, event = self.stream(sid)
        try:
            self.assertEqual(event()["type"], "hello")
            self.request(f"/api/sessions/{sid}/message", {"text": "stream"})
            self.assertEqual(event()["type"], "user")
            live = event()
            self.assertEqual((live["type"], live["delta"], live["seq"]), ("native_preview", "Hola 🦀", 1))
            page = self.wait_preview(sid, "Hola 🦀")
            self.assertTrue(page["state"]["busy"])
            self.assertEqual([e["type"] for e in page["history"]], ["user"])
            self.assertNotIn("Hola", (self.state / "sessions" / sid / "transcript.json").read_text())
            c2, e2 = self.stream(sid)
            try:
                self.assertTrue(e2()["resumed"])
                self.assertEqual(e2()["type"], "user")
                self.assertEqual(e2()["text"], "Hola 🦀")
                self.release.set()
                events = []
                while not events or events[-1]["type"] != "idle":
                    events.append(e2())
                self.assertEqual([e["type"] for e in events], [
                    "native_preview", "native_preview", "assistant", "turn_end", "idle"])
                self.assertEqual(events[0]["delta"], " mundo")
                self.assertTrue(events[1]["clear"])
                self.assertEqual(events[2]["text"], "Hola 🦀 mundo")
                self.assertNotIn("private reasoning", str(events))
            finally:
                c2.close()
        finally:
            self.release.set()
            c.close()
        done = self.idle(sid)
        self.assertEqual(done["native_preview"], "")
        self.assertEqual([e["text"] for e in done["history"] if e["type"] == "assistant"], ["Hola 🦀 mundo"])
        self.assertEqual(len(self.peer.requests), 1)

    def test_bound_cancel_and_crash_discard_preview_without_replay(self):
        self.handler = lambda h: self.gated(h, [self.delta("unfinished")],
                                             [self.delta(" answer")], "unfinished answer")
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        self.request(f"/api/sessions/{sid}/message", {"text": "cancel"})
        self.wait_preview(sid, "unfinished")
        self.request(f"/api/sessions/{sid}/interrupt", {})
        done = self.idle(sid)
        self.assertEqual(done["native_preview"], "")
        self.assertEqual(done["history"][-1]["status"], "interrupted")
        self.assertFalse(any(e["type"] == "assistant" for e in done["history"]))
        self.release.set()
        time.sleep(.1)
        self.release.clear()
        self.request(f"/api/sessions/{sid}/message", {"text": "crash"})
        self.wait_preview(sid, "unfinished")
        self.proc.kill()
        self.proc.communicate(timeout=5)
        self.proc = None
        self.release.set()
        self.start()
        done = self.idle(sid)
        self.assertEqual(done["native_preview"], "")
        self.assertFalse(any(e["type"] == "assistant" for e in done["history"]))
        self.assertEqual(len(self.peer.requests), 2)
        self.assertEqual(self.peer.requests[0][2]["prompt_cache_key"], self.peer.requests[1][2]["prompt_cache_key"])

    def test_split_literal_credential_never_enters_preview_or_history(self):
        self.handler = lambda h: self.gated(
            h, [self.delta("safe text fixture-new-")],
            [self.delta("access-b")], "unrelated terminal text")
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        c, event = self.stream(sid)
        try:
            event()
            self.request(f"/api/sessions/{sid}/message", {"text": "echo test"})
            event()
            preview = event()
            self.assertEqual(preview["delta"], "safe text ")
            self.wait_preview(sid, "safe text ")
            self.release.set()
            events = []
            while not events or events[-1]["type"] != "idle":
                events.append(event())
            self.assertNotIn("fixture-new-", str(events))
            self.assertNotIn("access-b", str(events))
            self.assertTrue(any(e.get("clear") for e in events))
        finally:
            c.close()
        done = self.idle(sid)
        self.assertEqual(done["history"][-1]["status"], "error")
        self.assertNotIn("fixture-new-", str(done))
        self.assertNotIn("access-b", str(done))
        self.assertEqual(len(self.peer.requests), 1)
        for f in (self.state / "sessions" / sid).rglob("*"):
            if f.is_file():
                self.assertNotIn(b"fixture-new-access-b", f.read_bytes())

    def test_cache_opt_out_and_legacy_bound_metadata_upgrade(self):
        self.write_config(dict(self.config, prompt_cache_key=False))
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        self.stop()
        # Emulate an otherwise valid checkpoint 33 conversation; before its
        # first request the new runtime must allocate and persist its UUID.
        meta = self.state / "sessions" / sid / ".state" / "meta.json"
        old = json.loads(meta.read_text())
        old.pop("session_id")
        meta.write_text(json.dumps(old))
        self.start()
        self.request(f"/api/sessions/{sid}/message", {"text": "no cache"})
        self.idle(sid)
        self.assertNotIn("prompt_cache_key", self.peer.requests[-1][2])
        self.assertNotIn("session_id", self.peer.requests[-1][1])
        self.assertEqual(uuid.UUID(hex=json.loads(meta.read_text())["session_id"]).version, 4)

    def test_native_terminal_stream_and_resume_same_actor(self):
        self.handler = lambda h: self.gated(h, [self.delta("terminal 🦀")],
                                             [self.delta(" answer")], "terminal 🦀 answer")
        spec_path = self.root / "spec.json"
        spec_path.write_text(json.dumps(self.spec))
        args = [BIN, "ask-bound-fixture", str(self.state), str(self.auth), str(spec_path)]
        p = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, cwd=self.home, env=self.env)
        p.stdin.write("terminal question")
        p.stdin.close()
        p.stdin = None
        try:
            # Reading the first preview before release proves this CLI does not
            # wait for the full provider response.
            self.assertTrue(select.select([p.stdout], [], [], 8)[0], "no terminal session")
            first = json.loads(p.stdout.readline())
            self.assertEqual(first["type"], "session")
            sid = first["id"]
            self.assertTrue(select.select([p.stdout], [], [], 8)[0], "no incremental terminal output")
            preview = json.loads(p.stdout.readline())
            self.assertEqual((preview["type"], preview["delta"]), ("preview", "terminal 🦀"))
            self.release.set()
            stdout, stderr = p.communicate(timeout=8)
            self.assertEqual(p.returncode, 0, stderr)
            events = [json.loads(line) for line in stdout.splitlines()]
            self.assertEqual([e["text"] for e in events if e["type"] == "assistant"], ["terminal 🦀 answer"])
            self.assertEqual(events[-1]["status"], "replied")
            self.assertEqual(events[-1]["observed_usage"]["input_tokens"], 123)
            self.assertNotIn("fixture-new-access-b", stdout + stderr)
            self.assertNotIn("ticket=", stdout + stderr)
        finally:
            self.release.set()
            if p.poll() is None:
                p.kill()
                p.communicate(timeout=5)
        self.handler = lambda h: tls.send(h, sse(ready([msg("terminal resumed")])))
        resumed = subprocess.run(args + [sid], input="again", text=True, capture_output=True,
                                 env=self.env, cwd=self.home, timeout=12)
        self.assertEqual(resumed.returncode, 0, resumed.stderr)
        events = [json.loads(line) for line in resumed.stdout.splitlines()]
        self.assertEqual(events[0]["id"], sid)
        self.assertEqual(events[-1]["status"], "replied")
        self.assertEqual(self.peer.requests[0][2]["prompt_cache_key"], self.peer.requests[1][2]["prompt_cache_key"])
        self.assertIn("terminal question", str(self.peer.requests[1][2]["input"]))

    @unittest.skipUnless(os.name == "posix", "SIGINT terminal contract")
    def test_native_terminal_sigint_cancels_turn_without_replay(self):
        self.handler = lambda h: self.gated(h, [self.delta("partial terminal")],
                                             [self.delta(" answer")], "partial terminal answer")
        spec_path = self.root / "spec.json"
        spec_path.write_text(json.dumps(self.spec))
        args = [BIN, "ask-bound-fixture", str(self.state), str(self.auth), str(spec_path)]
        p = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, cwd=self.home, env=self.env)
        p.stdin.write("cancel terminal")
        p.stdin.close()
        p.stdin = None
        try:
            self.assertTrue(select.select([p.stdout], [], [], 8)[0], "no session")
            sid = json.loads(p.stdout.readline())["id"]
            self.assertTrue(select.select([p.stdout], [], [], 8)[0], "no preview")
            self.assertEqual(json.loads(p.stdout.readline())["delta"], "partial terminal")
            p.send_signal(signal.SIGINT)
            stdout, stderr = p.communicate(timeout=8)
            self.assertEqual(p.returncode, 0, stderr)
            events = [json.loads(line) for line in stdout.splitlines()]
            self.assertEqual(events[-1]["status"], "interrupted")
            self.assertFalse(any(e["type"] == "assistant" for e in events))
            self.assertEqual(len(self.peer.requests), 1)
        finally:
            self.release.set()
            if p.poll() is None:
                p.kill()
                p.communicate(timeout=5)
        self.start()
        self.assertEqual(self.idle(sid)["native_preview"], "")
        self.assertEqual(len(self.peer.requests), 1)

    def interactive_args(self):
        spec_path = self.root / "terminal-spec.json"
        spec_path.write_text(json.dumps(self.spec))
        return [BIN, "terminal-bound-fixture", str(self.state), str(self.auth), str(spec_path)]

    def test_interactive_commands_do_not_contact_provider(self):
        r = subprocess.run(self.interactive_args(), input="/help\n/status\n/sessions\n/resume ../auth\n/new\n/other\n/quit\n",
                           capture_output=True, text=True, env=self.env, cwd=self.home, timeout=10)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("Invalid conversation ID", r.stdout)
        self.assertIn("No conversation selected", r.stdout)
        self.assertIn("0 listed conversations", r.stdout)
        self.assertFalse(self.peer.requests or self.refresh.requests)
        r = subprocess.run(self.interactive_args(), input="x" * 100001 + "\n",
                           capture_output=True, text=True, env=self.env, cwd=self.home, timeout=10)
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_interactive_multi_turn_new_and_resume(self):
        self.handler = lambda h: tls.send(h, sse(ready([msg("answer " + str(len(self.peer.requests)))])))
        r = subprocess.run(self.interactive_args(), input="first prompt\nsecond prompt\n/status\n/sessions\n/new\nthird prompt\n/quit\n",
                           capture_output=True, text=True, env=self.env, cwd=self.home, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        import re
        ids = re.findall(r"\[Session ([^;\] ]+)\]", r.stdout)
        self.assertEqual(len(ids), 3, r.stdout)
        self.assertEqual(ids[0], ids[1])
        self.assertNotEqual(ids[1], ids[2])
        self.assertEqual(len(self.peer.requests), 3)
        self.assertIn("first prompt", str(self.peer.requests[1][2]["input"]))
        self.assertNotIn("first prompt", str(self.peer.requests[2][2]["input"]))
        self.assertEqual(self.peer.requests[0][2]["prompt_cache_key"], self.peer.requests[1][2]["prompt_cache_key"])
        self.assertNotEqual(self.peer.requests[0][2]["prompt_cache_key"], self.peer.requests[2][2]["prompt_cache_key"])
        self.assertEqual(r.stdout.count("answer 1"), 1)
        self.assertIn("1 listed conversations", r.stdout)
        resumed = subprocess.run(self.interactive_args(), input=f"/resume {ids[0]}\nfourth prompt\n/quit\n",
                                 capture_output=True, text=True, env=self.env, cwd=self.home, timeout=10)
        self.assertEqual(resumed.returncode, 0, resumed.stderr)
        self.assertIn(f"Resumed {ids[0]}", resumed.stdout)
        self.assertEqual(len(self.peer.requests), 4)
        self.assertIn("second prompt", str(self.peer.requests[3][2]["input"]))
        self.assertNotIn("third prompt", str(self.peer.requests[3][2]["input"]))

    @unittest.skipUnless(os.name == "posix", "SIGINT terminal contract")
    def test_interactive_idle_interrupt_does_not_submit_prompt(self):
        p = subprocess.Popen(self.interactive_args(), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, env=self.env, cwd=self.home)
        try:
            out = bytearray()
            deadline = time.monotonic() + 5
            while b"You> " not in out:
                self.assertGreater(deadline - time.monotonic(), 0)
                self.assertTrue(select.select([p.stdout], [], [], max(0, deadline - time.monotonic()))[0])
                chunk = os.read(p.stdout.fileno(), 4096)
                self.assertTrue(chunk)
                out.extend(chunk)
            # Keep stdin open: exit must not depend on EOF or read completion.
            time.sleep(.05)
            p.send_signal(signal.SIGINT)
            p.wait(timeout=5)
            self.assertEqual(p.returncode, 0, p.stderr.read())
            self.assertIn(b"Exited", p.stdout.read())
            self.assertFalse(self.peer.requests or self.refresh.requests)
        finally:
            if p.poll() is None:
                p.kill()
                p.wait(timeout=5)
            p.stdin.close()
            p.stdout.close()
            p.stderr.close()

    def test_interactive_streamed_reply_printed_once(self):
        self.handler = lambda h: self.gated(h, [self.delta("streamed")],
                                             [self.delta(" answer")], "streamed answer")
        # Real pipe: the first chunk must arrive before the TLS peer releases the final answer.
        p = subprocess.Popen(self.interactive_args(), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, env=self.env, cwd=self.home)
        try:
            p.stdin.write(b"prompt\n")
            p.stdin.flush()
            output = bytearray()
            deadline = time.monotonic() + 4
            while b"Assistant: streamed" not in output:
                self.assertGreater(deadline - time.monotonic(), 0, bytes(output))
                self.assertTrue(select.select([p.stdout], [], [], max(0, deadline - time.monotonic()))[0])
                chunk = os.read(p.stdout.fileno(), 4096)
                self.assertTrue(chunk)
                output.extend(chunk)
            self.assertNotIn(b"Turn replied", output)
            self.release.set()
            p.stdin.write(b"/quit\n")
            p.stdin.flush()
            out, err = p.communicate(timeout=10)
            self.assertEqual(p.returncode, 0, err)
            self.assertEqual((bytes(output) + out).count(b"streamed"), 1)
            self.assertIn(b"Assistant: streamed answer", bytes(output) + out)
            self.assertEqual(len(self.peer.requests), 1)
        finally:
            self.release.set()
            if p.poll() is None:
                p.kill()
                p.communicate(timeout=5)

    @unittest.skipUnless(os.name == "posix", "SIGINT terminal contract")
    def test_interactive_stream_escape_cancel_and_continue(self):
        self.handler = lambda h: self.gated(h, [self.delta("partial\x1b]0;title\x07")],
                                             [self.delta(" answer")], "partial answer")
        with subprocess.Popen(self.interactive_args(), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.PIPE, env=self.env, cwd=self.home) as p:
            def until(needle, timeout=8):
                deadline = time.monotonic() + timeout
                out = bytearray()
                while needle not in out:
                    self.assertGreater(deadline - time.monotonic(), 0, bytes(out))
                    self.assertTrue(select.select([p.stdout], [], [], max(0, deadline - time.monotonic()))[0], bytes(out))
                    chunk = os.read(p.stdout.fileno(), 4096)
                    self.assertTrue(chunk, bytes(out))
                    out.extend(chunk)
                return bytes(out)
            try:
                until(b"You> ")
                p.stdin.write(b"cancel this\n")
                p.stdin.flush()
                preview = until(b"\\u{7}")
                self.assertIn(b"partial\\u{1b}]0;title", preview)
                self.assertNotIn(b"\x1b", preview)
                p.send_signal(signal.SIGINT)
                canceled = until(b"You> ")
                self.assertIn(b"Uncommitted preview discarded", canceled)
                self.assertIn(b"Turn interrupted", canceled)
                self.release.set()
                self.handler = lambda h: tls.send(h, sse(ready([msg("continuation after cancel")])))
                p.stdin.write(b"continue now\n/quit\n")
                p.stdin.flush()
                out, err = p.communicate(timeout=10)
                self.assertEqual(p.returncode, 0, err)
                self.assertIn(b"continuation after cancel", out)
                self.assertEqual(len(self.peer.requests), 2)
                self.assertNotIn(b"ticket=", preview + canceled + out + err)
            finally:
                self.release.set()
                if p.poll() is None:
                    p.kill()
                    p.wait(timeout=5)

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
