"""Opt-in bounded workspace, exercised with actual CLI/Tauri and loopback TLS."""
import hashlib
import json
import os
import select
import subprocess
import time
import unittest
from urllib.parse import parse_qs, urlsplit

import bound_agent_contract as bound
import tls_contract as tls
from contract import BIN
from provider_contract import msg, ready, sse


def call(n, args, name="workspace_files"):
    return {"type": "function_call", "id": f"fc-{n}", "call_id": f"call-{n}",
            "name": name, "arguments": json.dumps(args), "status": "completed"}


def revision(text):
    return hashlib.sha256(text.encode()).hexdigest()


@unittest.skipUnless(os.name == "posix", "Linux private workspace capability")
class BoundWorkspaceContract(unittest.TestCase):
    setUpClass = classmethod(bound.BoundAgentContract.setUpClass.__func__)
    tearDownClass = classmethod(bound.BoundAgentContract.tearDownClass.__func__)
    server = bound.BoundAgentContract.server
    write_config = bound.BoundAgentContract.write_config
    stop = bound.BoundAgentContract.stop
    request = bound.BoundAgentContract.request
    idle = bound.BoundAgentContract.idle
    rejects = bound.BoundAgentContract.rejects
    stream = bound.BoundAgentContract.stream
    wait_preview = bound.BoundAgentContract.wait_preview

    def setUp(self):
        bound.BoundAgentContract.setUp(self)
        self.workspace = self.root / "workspace"
        self.workspace.mkdir(mode=0o700)
        self.mark(self.workspace)
        (self.workspace / "src").mkdir(mode=0o700)
        (self.workspace / "src" / "main.rs").write_text("fn main() {}\n")
        self.outside = self.root / "outside.txt"
        self.outside.write_text("outside-canary")
        self.requests_start = 0

    @staticmethod
    def mark(path):
        marker = path / ".native-bound-workspace-fixture"
        marker.write_text("native synthetic workspace\n")
        marker.chmod(0o600)

    def start(self):
        self.proc = subprocess.Popen([BIN, "web-bound-workspace-fixture", str(self.state),
                                     str(self.auth), str(self.workspace)], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     text=True, env=self.env, cwd=self.home)
        self.proc.stdin.write(json.dumps(self.spec))
        self.proc.stdin.close()
        self.proc.stdin = None
        self.assertTrue(select.select([self.proc.stdout], [], [], 8)[0], "server did not start")
        url = urlsplit(self.proc.stdout.readline().strip())
        if url.hostname != "127.0.0.1":
            self.fail("workspace fixture failed to start: " + self.proc.stderr.read())
        self.port, self.token = url.port, parse_qs(url.query)["token"][0]
        self.requests_start = len(self.peer.requests)

    def script(self, outputs):
        start = len(self.peer.requests)
        def handler(h):
            index = len(self.peer.requests) - start - 1
            if index >= len(outputs):
                tls.send(h, b"unexpected request", status=500, ctype="text/plain")
                return
            tls.send(h, sse(ready(outputs[index])))
        self.handler = handler

    def turn(self, text="workspace task", sid=None):
        if sid is None:
            sid = self.request("/api/sessions", {})["id"]
        self.request(f"/api/sessions/{sid}/message", {"text": text})
        return sid, self.idle(sid)

    def test_read_create_replace_list_and_meter_multiple_rounds(self):
        new = "fn main() { println!(\"hello\"); }\n"
        self.script([
            [call(1, {"operation": "list", "path": "."})],
            [call(2, {"operation": "read", "path": "src/main.rs"})],
            [call(3, {"operation": "replace", "path": "src/main.rs", "text": new,
                      "expected_sha256": revision("fn main() {}\n")})],
            [call(4, {"operation": "create", "path": "src/helper.rs", "text": "pub fn helper() {}\n"})],
            [msg("workspace edits complete")],
        ])
        self.start()
        state = self.request("/api/state")
        self.assertEqual(state["native_bound_workspace"]["path"], str(self.workspace))
        self.assertEqual(sorted(p.name for p in self.workspace.iterdir()),
                         [".native-bound-workspace-fixture", "src"])
        self.assertIn("workspace", state["service"])
        sid, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "replied")
        self.assertEqual((self.workspace / "src/main.rs").read_text(), new)
        self.assertEqual((self.workspace / "src/helper.rs").read_text(), "pub fn helper() {}\n")
        self.assertEqual(sorted(p.name for p in (self.workspace / "src").iterdir()), ["helper.rs", "main.rs"])
        self.assertEqual(len(self.peer.requests), 5)
        for _, _, body in self.peer.requests:
            self.assertEqual([t["name"] for t in body["tools"]], ["workspace_files"])
            self.assertFalse(body["parallel_tool_calls"])
            self.assertEqual(body["prompt_cache_key"], self.peer.requests[0][2]["prompt_cache_key"])
        self.assertEqual(page["state"]["native_bound_usage"]["observed_responses"], 5)
        self.assertEqual(page["state"]["native_bound_usage"]["input_tokens"], 615)
        self.assertEqual(page["state"]["model_calls"], 0)
        self.assertEqual(len([e for e in page["history"] if e["type"] == "tool"]), 4)
        self.stop()
        self.start()
        self.assertEqual(self.idle(sid)["state"]["native_bound_usage"]["observed_responses"], 5)
        self.assertEqual(len(self.peer.requests), 5)

    def test_reject_escape_links_credentials_and_stale_revision(self):
        (self.workspace / "src/link.txt").symlink_to(self.outside)
        os.link(self.outside, self.workspace / "src/hard.txt")
        (self.workspace / "auth.json").write_text("private-canary")
        (self.workspace / "src/outdir").symlink_to(self.root, target_is_directory=True)
        bad = [
            {"operation": "read", "path": "../outside.txt"},
            {"operation": "read", "path": "src/link.txt"},
            {"operation": "replace", "path": "src/hard.txt", "text": "bad",
             "expected_sha256": revision("outside-canary")},
            {"operation": "read", "path": "auth.json"},
            {"operation": "create", "path": "src/outdir/evil.txt", "text": "bad"},
            {"operation": "replace", "path": "src/main.rs", "text": "bad",
             "expected_sha256": "0" * 64},
        ]
        self.script([[call(i+1, args)] for i, args in enumerate(bad)] + [[msg("rejected")]])
        self.start()
        sid, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "replied")
        self.assertEqual(self.outside.read_text(), "outside-canary")
        self.assertEqual((self.workspace / "src/main.rs").read_text(), "fn main() {}\n")
        self.assertFalse((self.root / "evil.txt").exists())
        requests = [r[2] for r in self.peer.requests]
        self.assertNotIn("private-canary", str(requests))
        self.assertNotIn("outside-canary", str(requests))
        results = [i["output"] for i in requests[-1]["input"] if i["type"]=="function_call_output"]
        self.assertEqual(len(results), len(bad))
        self.assertTrue(all("workspace_files:" in r for r in results), results)

    def test_selected_account_credential_in_workspace_text_is_withheld(self):
        (self.workspace / "note.txt").write_text("unsafe access fixture-new-access-b")
        self.script([[call(1, {"operation":"read", "path":"note.txt"})], [msg("withheld")]])
        self.start()
        sid, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "replied")
        body = self.peer.requests[-1][2]
        self.assertNotIn("fixture-new-access-b", str(body))
        self.assertIn("withheld", str(body))
        self.assertNotIn("fixture-new-access-b", str(page))
        for f in (self.state / "sessions" / sid).rglob("*"):
            if f.is_file(): self.assertNotIn(b"fixture-new-access-b", f.read_bytes())

    def test_unregistered_tool_and_last_round_no_mutation(self):
        self.start()
        self.script([[call(1, {"text": "x"}, "fixture_echo")]])
        _, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "error")
        self.assertEqual(len(self.peer.requests), 1)
        self.assertFalse(any(e["type"] == "tool" for e in page["history"]))
        self.script([[call(i+1, {"operation": "create", "path": f"file{i}.txt", "text": "ok"})]
                     for i in range(8)])
        _, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "stopped_limit")
        for i in range(7):
            self.assertTrue((self.workspace / f"file{i}.txt").is_file())
        self.assertFalse((self.workspace / "file7.txt").exists())

    def test_competing_runtime_and_replaced_root_fail_closed(self):
        self.start()
        second = self.root / "second"
        second.mkdir(mode=0o700)
        self.rejects(["web-bound-workspace-fixture", str(second), str(self.auth), str(self.workspace)], self.spec)
        # Explicitly move the approved root while the actor retains its descriptor.
        old = self.workspace.with_name("old-workspace")
        self.workspace.rename(old)
        self.workspace.mkdir(mode=0o700)
        self.mark(self.workspace)
        self.script([[call(1, {"operation": "create", "path": "forbidden.txt", "text": "bad"})],
                     [msg("refused root")]])
        _, page = self.turn()
        self.assertEqual(page["history"][-1]["status"], "replied")
        self.assertFalse((old / "forbidden.txt").exists())
        self.assertFalse((self.workspace / "forbidden.txt").exists())
        self.stop()
        self.rejects(["web-bound-workspace-fixture", str(self.state), str(self.auth), str(self.workspace)], self.spec)

    def test_no_replay_after_crash_followup(self):
        def handler(h):
            if len(self.peer.requests) == 1:
                tls.send(h, sse(ready([call(1, {"operation": "create", "path": "once.txt", "text": "once"})])))
            else:
                # Keep the next SSE response open until the actor is killed.
                h.send_response(200)
                h.send_header("Content-Type", "text/event-stream")
                h.send_header("Content-Length", "2048")
                h.end_headers()
                h.wfile.write(sse({"type":"response.output_text.delta","delta":"waiting"}))
                h.wfile.flush()
                self.release.wait(5)
        self.handler = handler
        self.start()
        sid = self.request("/api/sessions", {})["id"]
        self.request(f"/api/sessions/{sid}/message", {"text": "create then crash"})
        self.wait_preview(sid, "waiting")
        prior = (self.workspace / "once.txt").stat()
        self.proc.kill()
        self.proc.communicate(timeout=5)
        self.proc = None
        self.release.set()
        self.start()
        before = self.idle(sid)
        self.assertEqual(before["native_preview"], "")
        self.assertEqual(len(self.peer.requests), 2)
        self.script([[msg("after restart")]])
        _, page = self.turn("resume", sid)
        self.assertEqual(page["history"][-1]["status"], "replied")
        self.assertEqual((self.workspace / "once.txt").stat().st_ino, prior.st_ino)
        self.assertEqual((self.workspace / "once.txt").read_text(), "once")
        self.assertEqual(len(self.peer.requests), 3)

    def test_mode_separation_and_fixture_marker(self):
        unmarked = self.root / "unmarked"
        unmarked.mkdir(mode=0o700)
        self.rejects(["web-bound-workspace-fixture", str(self.state), str(self.auth), str(unmarked)], self.spec)
        self.rejects(["web-bound-workspace-fixture", str(self.state), str(self.auth), str(self.auth)], self.spec)
        self.rejects(["web-connected-workspace", str(self.state), str(self.auth), str(self.workspace),
                      "https://api.openai.com", "bob-profile", "--operator-approved-live"])
        self.rejects(["web-connected-workspace", str(self.state), str(self.auth), str(self.workspace),
                      "https://api.openai.com", "bob-profile", "--operator-approved-live", "--operator-approved-workspace"])
        self.start()
        self.stop()
        self.rejects(["web-bound-fixture", str(self.state), str(self.auth)], self.spec)
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_actual_cli_workspace_roundtrip(self):
        self.script([[call(1, {"operation":"create", "path":"terminal.txt", "text":"from terminal"})],
                     [msg("done")]])
        spec_file = self.root / "spec.json"
        spec_file.write_text(json.dumps(self.spec))
        r = subprocess.run([BIN, "ask-bound-workspace-fixture", str(self.state), str(self.auth),
                            str(self.workspace), str(spec_file)], input="terminal task",
                           capture_output=True, text=True, env=self.env, cwd=self.home, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        events = [json.loads(line) for line in r.stdout.splitlines()]
        self.assertEqual(events[0]["workspace"]["path"], str(self.workspace))
        self.assertEqual([e["name"] for e in events if e["type"] == "tool_start"], ["workspace_files"])
        self.assertEqual(events[-1]["status"], "replied")
        self.assertEqual((self.workspace / "terminal.txt").read_text(), "from terminal")

    def test_actual_interactive_workspace_roundtrip(self):
        self.script([[call(1, {"operation":"create", "path":"interactive.txt", "text":"private tool argument"})],
                     [msg("saved")], [msg("second reply")]])
        spec_file = self.root / "terminal-spec.json"
        spec_file.write_text(json.dumps(self.spec))
        r = subprocess.run([BIN, "terminal-bound-workspace-fixture", str(self.state), str(self.auth),
                            str(self.workspace), str(spec_file)], input="create file\nfollow up\n/quit\n",
                           capture_output=True, text=True, env=self.env, cwd=self.home, timeout=15)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("[Tool workspace_files started]", r.stdout)
        self.assertIn("[Tool workspace_files finished]", r.stdout)
        self.assertNotIn("private tool argument", r.stdout)
        self.assertIn("second reply", r.stdout)
        self.assertEqual((self.workspace / "interactive.txt").read_text(), "private tool argument")
        self.assertEqual(len(self.peer.requests), 3)

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"), "desktop executable not supplied")
    def test_actual_desktop_workspace_roundtrip(self):
        self.script([[call(1, {"operation":"create", "path":"desktop.txt", "text":"from desktop"})],
                     [msg("done")]])
        spec_file = self.root / "spec.json"
        spec_file.write_text(json.dumps(self.spec))
        env = dict(self.env, LD_LIBRARY_PATH=os.environ.get("FREEHAND_TAURI_LIBS", ""))
        r = subprocess.run([os.environ["FREEHAND_TAURI_BIN"], "--bound-workspace-fixture",
                            str(self.state), str(self.auth), str(self.workspace), str(spec_file), "--headless-check"],
                           capture_output=True, text=True, env=env, cwd=self.home, timeout=15)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.workspace / "desktop.txt").read_text(), "from desktop")
        self.assertEqual(len(self.peer.requests), 2)
