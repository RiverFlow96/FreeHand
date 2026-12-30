"""Exercise the actual restricted ACP stdio command against independent TLS peers."""
import json
import os
import queue
import subprocess
import threading
import unittest

import bound_workspace_contract as workspace
import bound_agent_contract as bound
import tls_contract as tls
from contract import BIN
from provider_contract import msg, ready, sse


class Peer:
    def __init__(self, owner):
        spec = owner.root / "acp-spec.json"
        spec.write_text(json.dumps(owner.spec))
        self.p = subprocess.Popen(
            [BIN, "acp-bound-workspace-fixture", str(owner.state), str(owner.auth), str(owner.workspace), str(spec)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=owner.env, cwd=owner.home)
        self.inbox = queue.Queue()
        self.messages = []
        self.counter = 0
        threading.Thread(target=self.read, daemon=True).start()
        owner.addCleanup(self.close)

    def read(self):
        for line in self.p.stdout:
            try:
                self.inbox.put(json.loads(line))
            except ValueError:
                self.inbox.put({"invalid_stdout": line.decode(errors="replace")})
        self.inbox.put({"eof": True})

    def send(self, method, params=None, *, notify=False, rid=None):
        self.counter += 1
        row = {"jsonrpc":"2.0", "method":method, "params":params or {}}
        if not notify:
            row["id"] = rid if rid is not None else self.counter
        self.raw(json.dumps(row).encode() + b"\n")
        return row.get("id")

    def raw(self, data):
        self.p.stdin.write(data)
        self.p.stdin.flush()

    def until(self, pred):
        for _ in range(1024):
            item = self.inbox.get(timeout=12)
            assert not item.get("invalid_stdout"), item
            assert not item.get("eof"), "ACP stopped unexpectedly"
            self.messages.append(item)
            if pred(item):
                return item
        raise AssertionError("Too many ACP messages")

    def response(self, rid):
        return self.until(lambda item: "id" in item and item["id"] == rid)

    def request(self, method, params=None):
        answer = self.response(self.send(method, params))
        assert "error" not in answer, answer
        return answer["result"]

    def init(self):
        return self.request("initialize", {"protocolVersion":1, "clientCapabilities":{}})

    def new(self, root):
        return self.request("session/new", {"cwd":str(root), "mcpServers":[]})["sessionId"]

    def prompt(self, sid, text):
        return self.send("session/prompt", {"sessionId":sid, "prompt":[{"type":"text", "text":text}]})

    def close(self):
        if not self.p.stdin.closed:
            self.p.stdin.close()
        try:
            self.p.wait(timeout=25)
        except subprocess.TimeoutExpired:
            self.p.kill()
            self.p.wait(timeout=5)
            raise
        finally:
            self.p.stdout.close()
            self.p.stderr.close()


def updates(peer, sid, kind):
    return [m["params"]["update"] for m in peer.messages if m.get("method") == "session/update"
            and m["params"]["sessionId"] == sid and m["params"]["update"]["sessionUpdate"] == kind]


@unittest.skipUnless(os.name == "posix", "Linux approved workspace")
class NativeACPContract(unittest.TestCase):
    setUpClass = workspace.BoundWorkspaceContract.setUpClass.__func__
    setUpClass = classmethod(setUpClass)
    tearDownClass = classmethod(workspace.BoundWorkspaceContract.tearDownClass.__func__)
    setUp = workspace.BoundWorkspaceContract.setUp
    server = workspace.BoundWorkspaceContract.server
    write_config = workspace.BoundWorkspaceContract.write_config
    stop = workspace.BoundWorkspaceContract.stop
    mark = staticmethod(workspace.BoundWorkspaceContract.mark)
    script = workspace.BoundWorkspaceContract.script
    gated = bound.BoundAgentContract.gated
    delta = staticmethod(bound.BoundAgentContract.delta)

    def test_initialize_reject_routes_and_unsupported_content_without_inference(self):
        peer = Peer(self)
        self.assertEqual(peer.response(peer.send("session/new", {"cwd":str(self.workspace), "mcpServers":[]}))["error"]["code"], -32600)
        hello = peer.init()
        self.assertEqual(hello["protocolVersion"], 1)
        self.assertTrue(hello["agentCapabilities"]["loadSession"])
        self.assertFalse(hello["agentCapabilities"]["mcpCapabilities"]["http"])
        for params in (
            {"cwd":str(self.root),"mcpServers":[]},
            {"cwd":str(self.workspace),"mcpServers":[{"command":"nope"}]},
            {"cwd":str(self.workspace),"mcpServers":[],"systemPrompt":"change"},
        ):
            self.assertEqual(peer.response(peer.send("session/new",params))["error"]["code"], -32602)
        sid = peer.new(self.workspace)
        for content in ([{"type":"image","data":"abc"}], [], [{"type":"text","text":"x"*100001}]):
            r = peer.response(peer.send("session/prompt",{"sessionId":sid,"prompt":content}))
            self.assertEqual(r["error"]["code"], -32602)
        self.assertEqual(peer.response(peer.send("session/load",{"sessionId":sid}))["error"]["code"], -32602)
        peer.raw(b"{bad json\n")
        self.assertEqual(peer.response(None)["error"]["code"], -32700)
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_multiturn_resource_link_and_tool_updates(self):
        self.script([[workspace.call(1, {"operation":"create","path":"acp.txt","text":"private-tool-text"})],
                     [msg("saved")], [msg("continued")]])
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        request = peer.send("session/prompt", {"sessionId":sid,"prompt":[
            {"type":"text","text":"create a file"},
            {"type":"resource_link","name":"reference","uri":"https://example.invalid/inert"}]})
        self.assertEqual(peer.response(request)["result"], {"stopReason":"end_turn"})
        self.assertEqual((self.workspace / "acp.txt").read_text(), "private-tool-text")
        start = updates(peer,sid,"tool_call")
        end = updates(peer,sid,"tool_call_update")
        self.assertEqual(len(start),1)
        self.assertEqual(start[0]["toolCallId"],end[0]["toolCallId"])
        self.assertEqual(end[0]["status"],"completed")
        self.assertNotIn("private-tool-text",json.dumps(peer.messages))
        self.assertIn("reference: https://example.invalid/inert",str(self.peer.requests[0][2]["input"]))
        self.assertEqual(peer.response(peer.prompt(sid,"follow up"))["result"]["stopReason"], "end_turn")
        self.assertIn("create a file",str(self.peer.requests[2][2]["input"]))
        self.assertEqual(len(self.peer.requests),3)

    def test_load_replays_complete_history_without_requests_or_mutations(self):
        self.script([[workspace.call(1, {"operation":"create","path":"once.txt","text":"private-output"})],
                     [msg("saved")], [msg("second")], [msg("resumed")]])
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        self.assertEqual(peer.response(peer.prompt(sid,"first step"))["result"]["stopReason"],"end_turn")
        self.assertEqual(peer.response(peer.prompt(sid,"second step"))["result"]["stopReason"],"end_turn")
        peer.close()
        root = self.state / "sessions" / sid
        file = self.workspace / "once.txt"
        prior = file.stat().st_mtime_ns
        snapshot = {str(f.relative_to(root)):f.read_bytes() for f in root.rglob("*") if f.is_file()}
        resumed = Peer(self)
        resumed.init()
        params = {"sessionId":sid,"cwd":str(self.workspace),"mcpServers":[]}
        self.assertEqual(resumed.request("session/load",params),{})
        self.assertEqual(len(self.peer.requests),3)
        self.assertEqual(file.stat().st_mtime_ns,prior)
        self.assertEqual(snapshot,{str(f.relative_to(root)):f.read_bytes() for f in root.rglob("*") if f.is_file()})
        self.assertEqual([u["content"]["text"] for u in updates(resumed,sid,"user_message_chunk")],["first step","second step"])
        self.assertEqual([u["content"]["text"] for u in updates(resumed,sid,"agent_message_chunk")],["saved","second"])
        starts = updates(resumed,sid,"tool_call")
        ends = updates(resumed,sid,"tool_call_update")
        self.assertEqual(len(starts),1)
        self.assertEqual(starts[0]["toolCallId"],ends[0]["toolCallId"])
        self.assertEqual(ends[0]["status"],"completed")
        self.assertNotIn("private-output",json.dumps(resumed.messages))
        self.assertIn("error",resumed.response(resumed.send("session/load",params)))
        self.assertEqual(resumed.response(resumed.prompt(sid,"continue"))["result"]["stopReason"],"end_turn")
        self.assertEqual(len(self.peer.requests),4)
        self.assertIn("first step",str(self.peer.requests[-1][2]))
        self.assertEqual(self.peer.requests[0][2]["prompt_cache_key"],self.peer.requests[-1][2]["prompt_cache_key"])

    def test_load_rejects_corruption_and_invalid_scope_before_updates(self):
        self.script([[msg("saved")]])
        p = Peer(self)
        p.init()
        sid = p.new(self.workspace)
        self.assertEqual(p.response(p.prompt(sid,"hello"))["result"]["stopReason"],"end_turn")
        p.close()
        root = self.state / "sessions" / sid
        journal = root / "log" / "journal.jsonl"
        original = journal.read_bytes()
        journal.write_bytes(original.replace(b'"saved"',b'"altered"'))
        p = Peer(self)
        p.init()
        valid = {"sessionId":sid,"cwd":str(self.workspace),"mcpServers":[]}
        for params in (valid, dict(valid,cwd=str(self.root)),dict(valid,sessionId="../other"),
                       dict(valid,mcpServers=[{"command":"no"}]),dict(valid,systemPrompt="change")):
            self.assertIn("error",p.response(p.send("session/load",params)))
        self.assertFalse(any(m.get("method")=="session/update" for m in p.messages))
        self.assertEqual(len(self.peer.requests),1)
        journal.write_bytes(original)
        # Wrong metadata binding is likewise rejected even if the journal has
        # not changed; avoid a silent routing change on the next prompt.
        cfg=root/"config.json"
        data=json.loads(cfg.read_text())
        data["model"]="wrong-model"
        cfg.write_text(json.dumps(data))
        self.assertIn("error",p.response(p.send("session/load",valid)))
        self.assertFalse(any(m.get("method")=="session/update" for m in p.messages))
        self.assertEqual(len(self.peer.requests),1)

    def test_load_cancelled_turn_omits_transient_preview(self):
        self.handler = lambda h: self.gated(h,[self.delta("transient")],[self.delta(" reply")],"transient reply")
        p=Peer(self);p.init();sid=p.new(self.workspace);rid=p.prompt(sid,"cancel me")
        p.until(lambda m: m.get("params",{}).get("update",{}).get("content",{}).get("text")=="transient")
        p.send("session/cancel",{"sessionId":sid},notify=True)
        self.assertEqual(p.response(rid)["result"]["stopReason"],"cancelled")
        self.release.set();p.close()
        p=Peer(self);p.init()
        self.assertEqual(p.request("session/load",{"sessionId":sid,"cwd":str(self.workspace),"mcpServers":[]}),{})
        self.assertEqual([u["content"]["text"] for u in updates(p,sid,"user_message_chunk")],["cancel me"])
        self.assertFalse(updates(p,sid,"agent_message_chunk"))
        self.assertEqual(len(self.peer.requests),1)

    def test_load_legacy_long_history_drains_bounded_writer(self):
        # Create a genuine native session, then populate a pre-digest historical
        # checkpoint without provider calls. The independently hashed transcript
        # and complete journal match exactly; 300 messages exceed queue capacity.
        import hashlib
        p=Peer(self);p.init();sid=p.new(self.workspace);p.close()
        root=self.state/"sessions"/sid
        rows=[];items=[]
        for n in range(1,151):
            user=f"user {n}";assistant=f"assistant {n}"
            rows.extend([{"kind":"user","turn":n,"ts":n,"images":0,"text":user},
                         {"kind":"assistant","turn":n,"ts":n,"text":assistant},
                         {"kind":"turn_end","turn":n,"ts":n,"status":"replied"}])
            items.extend([{"type":"message","role":"user","content":[{"type":"input_text","text":user}]},
                          {"type":"message","role":"assistant","content":[{"type":"output_text","text":assistant}]}])
        (root/"messages.json").write_text(json.dumps([{"text":f"user {n}","items":2*(n-1),"time":n,"commit":None} for n in range(1,151)]))
        tx=json.dumps({"items":items}).encode()
        (root/"transcript.json").write_bytes(tx)
        (root/".state"/"transcript.last_good.json").write_bytes(tx)
        (root/"log"/"journal.jsonl").write_text("".join(json.dumps(r)+"\n" for r in rows))
        meta=root/".state"/"meta.json";m=json.loads(meta.read_text())
        cfg=json.loads((root/"config.json").read_text())
        m.update(turn=150,status="replied",transcript_sha=hashlib.sha256(tx).hexdigest(),
                 native_bound_mode=cfg["native_bound_mode"],native_bound_workspace=cfg["native_bound_workspace"])
        m.pop("journal_sha",None)
        meta.write_text(json.dumps(m))
        p=Peer(self);p.init()
        self.assertEqual(p.request("session/load",{"sessionId":sid,"cwd":str(self.workspace),"mcpServers":[]}),{})
        self.assertEqual([u["content"]["text"] for u in updates(p,sid,"user_message_chunk")],
                         [f"user {n}" for n in range(1,151)])
        self.assertEqual([u["content"]["text"] for u in updates(p,sid,"agent_message_chunk")],
                         [f"assistant {n}" for n in range(1,151)])
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_stream_once_and_independent_sessions(self):
        self.handler = lambda h: self.gated(h,[self.delta("live")],[self.delta(" reply")],"live reply")
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        other = peer.new(self.workspace)
        rid = peer.prompt(sid,"first prompt")
        peer.until(lambda m: m.get("params",{}).get("update",{}).get("content",{}).get("text") == "live")
        self.assertFalse(any(m.get("id")==rid for m in peer.messages))
        self.release.set()
        self.assertEqual(peer.response(rid)["result"]["stopReason"],"end_turn")
        self.assertEqual("".join(u["content"]["text"] for u in updates(peer,sid,"agent_message_chunk")),"live reply")
        self.handler = lambda h: tls.send(h,sse(ready([msg("other")])))
        self.assertEqual(peer.response(peer.prompt(other,"other prompt"))["result"]["stopReason"],"end_turn")
        self.assertNotIn("first prompt",str(self.peer.requests[1][2]["input"]))
        self.assertNotEqual(self.peer.requests[0][2]["prompt_cache_key"],self.peer.requests[1][2]["prompt_cache_key"])

    def test_concurrent_sessions_cancel_only_selected(self):
        def handler(h):
            # The first request has already emitted its preview before the next begins.
            if len(self.peer.requests) == 1:
                self.gated(h,[self.delta("first partial")],[self.delta(" suffix")],"first partial suffix")
            else:
                tls.send(h,sse(ready([msg("other finished")])))
        self.handler = handler
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        other = peer.new(self.workspace)
        rid = peer.prompt(sid,"first active")
        peer.until(lambda m:m.get("params",{}).get("update",{}).get("content",{}).get("text")=="first partial")
        other_rid = peer.prompt(other,"other active")
        self.assertEqual(peer.response(other_rid)["result"]["stopReason"],"end_turn")
        self.assertFalse(any(m.get("id")==rid for m in peer.messages))
        peer.send("session/cancel",{"sessionId":sid},notify=True)
        self.assertEqual(peer.response(rid)["result"]["stopReason"],"cancelled")
        self.assertIn("other finished","".join(u["content"]["text"] for u in updates(peer,other,"agent_message_chunk")))
        self.assertEqual(len(self.peer.requests),2)
        self.release.set()

    def test_busy_and_duplicate_cancel_continue(self):
        self.handler = lambda h: self.gated(h,[self.delta("partial")],[self.delta(" suffix")],"partial suffix")
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        rid = peer.prompt(sid,"cancel me")
        peer.until(lambda m: m.get("params",{}).get("update",{}).get("content",{}).get("text") == "partial")
        busy = peer.response(peer.prompt(sid,"do not steer"))
        self.assertEqual(busy["error"]["code"],-32000)
        peer.send("session/prompt",{"sessionId":sid,"prompt":[{"type":"text","text":"duplicate"}]},rid=rid)
        self.assertEqual(peer.response(None)["error"]["code"],-32600)
        peer.send("session/cancel",{"sessionId":sid},notify=True)
        self.assertEqual(peer.response(rid)["result"],{"stopReason":"cancelled"})
        self.assertEqual(len(self.peer.requests),1)
        self.release.set()
        self.handler = lambda h: tls.send(h,sse(ready([msg("after cancel")])))
        self.assertEqual(peer.response(peer.prompt(sid,"again"))["result"]["stopReason"],"end_turn")
        self.assertEqual(len(self.peer.requests),2)
        self.assertNotIn("do not steer",str(self.peer.requests[1][2]["input"]))

    def test_eof_cancels_active_turn_and_exits(self):
        self.handler = lambda h: self.gated(h,[self.delta("partial EOF")],[self.delta(" suffix")],"partial EOF suffix")
        peer = Peer(self)
        peer.init()
        sid = peer.new(self.workspace)
        rid = peer.prompt(sid,"EOF cancellation")
        peer.until(lambda m:m.get("params",{}).get("update",{}).get("content",{}).get("text")=="partial EOF")
        peer.p.stdin.close()
        self.assertEqual(peer.response(rid)["result"]["stopReason"],"cancelled")
        peer.p.wait(timeout=10)
        self.assertEqual(peer.p.returncode,0)
        self.assertEqual(len(self.peer.requests),1)
        self.release.set()

    def test_closed_stdout_cancels_active_and_exits(self):
        import select
        self.handler = lambda h:self.gated(h,[self.delta("partial closed")],
                                          [self.delta(" suffix")],"partial closed suffix")
        spec = self.root / "closed-spec.json"
        spec.write_text(json.dumps(self.spec))
        p = subprocess.Popen([BIN,"acp-bound-workspace-fixture",str(self.state),str(self.auth),str(self.workspace),str(spec)],
                             stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,
                             env=self.env,cwd=self.home)
        def send(rid, method, params):
            p.stdin.write((json.dumps({"jsonrpc":"2.0","id":rid,"method":method,"params":params})+"\n").encode())
            p.stdin.flush()
        def read():
            self.assertTrue(select.select([p.stdout],[],[],10)[0])
            return json.loads(p.stdout.readline())
        try:
            send(1,"initialize",{"protocolVersion":1})
            self.assertEqual(read()["id"],1)
            send(2,"session/new",{"cwd":str(self.workspace),"mcpServers":[]})
            sid=read()["result"]["sessionId"]
            send(3,"session/prompt",{"sessionId":sid,"prompt":[{"type":"text","text":"closed stdout"}]})
            self.assertEqual(read()["params"]["update"]["content"]["text"],"partial closed")
            p.stdout.close()
            # Another non-inference reply detects the dead client before the held provider completes.
            send(4,"session/new",{"cwd":str(self.workspace),"mcpServers":[]})
            p.wait(timeout=10)
            self.assertNotEqual(p.returncode,0)
            self.assertEqual(len(self.peer.requests),1)
        finally:
            self.release.set()
            if p.poll() is None:
                p.kill()
                p.wait(timeout=5)
            p.stdin.close()
            p.stdout.close()
            p.stderr.close()

    def test_oversized_frame_refused(self):
        peer = Peer(self)
        peer.raw(b"x"*(1024*1024+2)+b"\n")
        self.assertEqual(peer.response(None)["error"]["code"],-32600)
        peer.p.wait(timeout=5)
        self.assertNotEqual(peer.p.returncode,0)
        self.assertFalse(self.peer.requests or self.refresh.requests)


if __name__ == "__main__":
    unittest.main()
