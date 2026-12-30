"""Native bound API-key actor: actual HTTP, terminal, ACP and Tauri over marked TLS."""
import json
import os
import subprocess
import unittest

import bound_agent_contract as bound
import bound_workspace_contract as workspace
import acp_native_contract as acp
import tls_contract as tls
from contract import BIN
from provider_contract import msg, ready, sse

CHAT_USAGE = {"prompt_tokens":100,"completion_tokens":10,
              "prompt_tokens_details":{"cached_tokens":30,"cache_write_tokens":5},
              "completion_tokens_details":{"reasoning_tokens":2}}
ANTH_USAGE = {"input_tokens":10,"cache_read_input_tokens":30,"cache_creation_input_tokens":5,"output_tokens":10}


def answer(protocol, text=None, call=None, usage=True):
    if protocol == "openai-responses":
        payload = ready([workspace.call(1,call)] if call else [msg(text)])
        if not usage:
            payload["response"].pop("usage")
        return sse(payload)
    if protocol == "openai-chat":
        delta = {"content":text} if text is not None else {"tool_calls":[
            {"index":0,"id":"native-call-1","type":"function",
             "function":{"name":"workspace_files","arguments":json.dumps(call)}}]}
        frames = [{"model":"offline-fixture","choices":[{"delta":delta,"finish_reason":"tool_calls" if call else "stop"}]}]
        if usage:
            frames.append({"choices":[],"usage":CHAT_USAGE})
        return b"".join(sse(f) for f in frames)+b"data: [DONE]\n\n"
    start = {"id":"synthetic","type":"message","role":"assistant","model":"offline-fixture",
             "content":[],"stop_reason":None}
    if usage:
        start["usage"] = ANTH_USAGE
    block = {"type":"text","text":""} if text is not None else {
        "type":"tool_use","id":"native-call-1","name":"workspace_files","input":{}}
    delta = {"type":"text_delta","text":text} if text is not None else {
        "type":"input_json_delta","partial_json":json.dumps(call)}
    frames = [{"type":"message_start","message":start},
              {"type":"content_block_start","index":0,"content_block":block},
              {"type":"content_block_delta","index":0,"delta":delta},
              {"type":"content_block_stop","index":0},
              {"type":"message_delta","delta":{"stop_reason":"tool_use" if call else "end_turn"}},
              {"type":"message_stop"}]
    return b"".join(b"event: "+f["type"].encode()+b"\n"+sse(f) for f in frames)


@unittest.skipUnless(os.name=="posix","Unix bound actor")
class BoundApiKeyContract(unittest.TestCase):
    setUpClass = classmethod(bound.BoundAgentContract.setUpClass.__func__)
    tearDownClass = classmethod(bound.BoundAgentContract.tearDownClass.__func__)
    setUp = workspace.BoundWorkspaceContract.setUp
    server = bound.BoundAgentContract.server
    write_config = bound.BoundAgentContract.write_config
    stop = bound.BoundAgentContract.stop
    request = bound.BoundAgentContract.request
    idle = bound.BoundAgentContract.idle
    rejects = bound.BoundAgentContract.rejects
    stream = bound.BoundAgentContract.stream
    wait_preview = bound.BoundAgentContract.wait_preview
    mark = staticmethod(workspace.BoundWorkspaceContract.mark)
    start = workspace.BoundWorkspaceContract.start
    turn = workspace.BoundWorkspaceContract.turn

    def configure(self, provider):
        self.provider = provider
        origin, base, key = {
            "openai-responses":("https://api.openai.com","https://api.openai.com/v1","FIXTURE_CUSTOM_KEY"),
            "openai-chat":("https://example.invalid","https://example.invalid/v1","FIXTURE_CUSTOM_KEY"),
            "anthropic":("https://api.anthropic.com","https://api.anthropic.com","ANTHROPIC_API_KEY")
        }[provider]
        self.write_config({"provider":provider,"auth":"api_key","model":"offline-fixture",
                           "api_base":base,"api_key_env":key,"prompt_cache_key":True})
        self.spec.update(selection={},approved_origin=origin,
                         provider_base=self.peer.origin+("" if provider=="anthropic" else "/v1"))
        self.spec.pop("refresh_base",None)
        self.spec.pop("refresh_origin",None)
        self.state=self.root / ("state-"+provider)
        if not self.state.exists(): self.state.mkdir(mode=0o700)
        self.key = "fixture-anthropic-api-key" if provider=="anthropic" else "fixture-custom-api-key"

    def script_raw(self, replies):
        start=len(self.peer.requests)
        def handler(h):
            i=len(self.peer.requests)-start-1
            if i>=len(replies):
                tls.send(h,b"unexpected",status=500,ctype="text/plain")
            else:
                tls.send(h,replies[i])
        self.handler=handler

    def check_wire(self, requests, with_tools=True):
        for path,headers,body in requests:
            self.assertEqual(body["model"],"offline-fixture")
            self.assertTrue(body["stream"])
            if self.provider=="anthropic":
                self.assertEqual(path,"/v1/messages?beta=true")
                self.assertEqual(headers["x-api-key"],self.key)
                self.assertNotIn("authorization",headers)
                self.assertEqual([t["name"] for t in body["tools"]],["workspace_files"] if with_tools else [])
                self.assertNotIn("prompt_cache_key",body)
            elif self.provider=="openai-chat":
                self.assertEqual(path,"/v1/chat/completions")
                self.assertEqual(headers["authorization"],"Bearer "+self.key)
                self.assertEqual([t["function"]["name"] for t in body["tools"]],["workspace_files"] if with_tools else [])
                self.assertNotIn("prompt_cache_key",body)
            else:
                self.assertEqual(path,"/v1/responses")
                self.assertEqual(headers["authorization"],"Bearer "+self.key)
                self.assertEqual([t["name"] for t in body["tools"]],["workspace_files"] if with_tools else [])
                self.assertEqual(headers["session_id"].replace("-",""),body["prompt_cache_key"].replace("-",""))
            self.assertNotIn(self.key,json.dumps(body))
        self.assertFalse(self.refresh.requests)

    def test_all_three_actual_workspace_and_restart(self):
        for provider in ("openai-responses","openai-chat","anthropic"):
            with self.subTest(provider=provider):
                try:
                    self.configure(provider)
                    filename=provider+".txt"
                    before=len(self.peer.requests)
                    self.script_raw([answer(provider,call={"operation":"create","path":filename,"text":"one write"}),
                                     answer(provider,"saved")])
                    self.start()
                    state=self.request("/api/state")
                    self.assertEqual(state["provider"],provider)
                    self.assertIn("API-key",state["service"])
                    sid,page=self.turn("create once")
                    self.assertEqual(page["history"][-1]["status"],"replied")
                    self.assertEqual((self.workspace/filename).read_text(),"one write")
                    self.assertEqual(page["state"]["native_bound_usage"]["observed_responses"],2)
                    expected={"openai-responses":(246,200,0),"openai-chat":(200,60,10),"anthropic":(90,60,10)}[provider]
                    u=page["state"]["native_bound_usage"]
                    self.assertEqual((u["input_tokens"],u["cached_input_tokens"],u["cache_write_tokens"]),expected)
                    self.stop()
                    self.script_raw([answer(provider,"after restart")])
                    self.start()
                    _,resumed=self.turn("continue",sid)
                    self.assertEqual(resumed["history"][-1]["status"],"replied")
                    self.assertEqual(resumed["state"]["native_bound_usage"]["observed_responses"],3)
                    self.assertEqual(len(self.peer.requests)-before,3)
                    self.check_wire(self.peer.requests[before:])
                    self.assertIn("one write",str(self.peer.requests[-1][2]))
                    self.assertEqual((self.workspace/filename).read_text(),"one write")
                    self.stop()
                finally:
                    self.stop()

    def test_text_no_tools_absent_usage_not_reported(self):
        for provider in ("openai-chat","anthropic"):
            with self.subTest(provider=provider):
                self.configure(provider)
                before=len(self.peer.requests)
                self.script_raw([answer(provider,"answer without meter",usage=False)])
                bound.BoundAgentContract.start(self)
                sid=self.request("/api/sessions",{})["id"]
                self.request(f"/api/sessions/{sid}/message",{"text":"plain question"})
                page=self.idle(sid)
                self.assertEqual(page["history"][-1]["status"],"replied")
                u=page["state"]["native_bound_usage"]
                self.assertEqual((u["observed_responses"],u["usage_reported"]), (1,0))
                self.check_wire(self.peer.requests[before:],with_tools=False)
                self.stop()

    def test_secret_input_and_workspace_result_withheld(self):
        self.configure("openai-chat")
        (self.workspace/"note.txt").write_text("secret "+self.key)
        self.script_raw([answer(self.provider,call={"operation":"read","path":"note.txt"}),
                         answer(self.provider,"safely withheld")])
        self.start()
        sid=self.request("/api/sessions",{})["id"]
        self.request(f"/api/sessions/{sid}/message",{"text":"secret "+self.key},expected=403)
        self.assertFalse(self.peer.requests)
        _,page=self.turn("read note",sid)
        self.assertEqual(page["history"][-1]["status"],"replied")
        self.assertNotIn(self.key,json.dumps(page))
        self.assertNotIn(self.key,json.dumps(self.peer.requests[1][2]))
        for f in self.state.rglob("*"):
            if f.is_file(): self.assertNotIn(self.key.encode(),f.read_bytes(),str(f))
        self.assertIn("withheld",json.dumps(page))

    def test_streamed_split_key_is_refused_and_cancel_is_clean(self):
        self.configure("openai-chat")
        first=sse({"choices":[{"delta":{"content":"safe fixture-custom-"},"finish_reason":None}]})
        last=sse({"choices":[{"delta":{"content":"api-key"},"finish_reason":"stop"}]})+b"data: [DONE]\n\n"
        def gated(h):
            h.send_response(200)
            h.send_header("Content-Type","text/event-stream")
            h.send_header("Content-Length",str(len(first)+len(last)))
            h.end_headers()
            h.wfile.write(first);h.wfile.flush()
            self.release.wait(5)
            h.wfile.write(last);h.wfile.flush()
        self.handler=gated
        self.start()
        sid=self.request("/api/sessions",{})["id"]
        conn,event=self.stream(sid)
        try:
            event()
            self.request(f"/api/sessions/{sid}/message",{"text":"stream key test"})
            event()
            self.assertEqual(event()["delta"],"safe ")
            self.wait_preview(sid,"safe ")
            self.release.set()
            events=[]
            while not events or events[-1]["type"]!="idle":
                events.append(event())
            self.assertNotIn("fixture-custom-",json.dumps(events))
            self.assertNotIn("api-key",json.dumps([e for e in events if e["type"]=="native_preview"]))
            self.assertEqual(self.idle(sid)["history"][-1]["status"],"error")
        finally:
            conn.close()
        self.release.clear()
        first=sse({"choices":[{"delta":{"content":"waiting"},"finish_reason":None}]})
        last=answer(self.provider,"waited")
        self.request(f"/api/sessions/{sid}/message",{"text":"cancel me"})
        self.wait_preview(sid,"waiting")
        self.request(f"/api/sessions/{sid}/interrupt",{})
        self.assertEqual(self.idle(sid)["history"][-1]["status"],"interrupted")
        self.release.set()
        self.assertEqual(len(self.peer.requests),2)

    def test_anthropic_crash_after_write_does_not_replay(self):
        self.configure("anthropic")
        def handler(h):
            if len(self.peer.requests)==1:
                tls.send(h,answer(self.provider,call={"operation":"create","path":"once.txt","text":"once"}))
            else:
                raw=answer(self.provider,"waiting")
                # Send through the text delta, but withhold its terminal event.
                end=raw.index(b"event: content_block_stop")
                h.send_response(200)
                h.send_header("Content-Type","text/event-stream")
                h.send_header("Content-Length",str(len(raw)))
                h.end_headers()
                h.wfile.write(raw[:end]);h.wfile.flush()
                self.release.wait(5)
                h.wfile.write(raw[end:]);h.wfile.flush()
        self.handler=handler
        self.start()
        sid=self.request("/api/sessions",{})["id"]
        self.request(f"/api/sessions/{sid}/message",{"text":"write then crash"})
        self.wait_preview(sid,"waiting")
        inode=(self.workspace/"once.txt").stat().st_ino
        self.proc.kill()
        self.proc.communicate(timeout=5)
        self.proc=None
        self.release.set()
        self.script_raw([answer(self.provider,"resumed")])
        self.start()
        self.assertEqual(self.idle(sid)["history"][-1]["status"],"interrupted")
        _,page=self.turn("continue",sid)
        self.assertEqual(page["history"][-1]["status"],"replied")
        self.assertEqual((self.workspace/"once.txt").stat().st_ino,inode)
        self.assertEqual(len(self.peer.requests),3)
        self.assertIn("native-call-1",json.dumps(self.peer.requests[-1][2]))

    def test_unauthorized_route_and_mode_selection_fail_without_network(self):
        self.configure("openai-chat")
        self.rejects(["web-connected-workspace",str(self.state),str(self.auth),str(self.workspace),
                      "https://example.invalid","-","--operator-approved-live","--operator-approved-workspace"])
        self.rejects(["web-api-key-workspace",str(self.state),str(self.auth),str(self.workspace),
                      "https://wrong.invalid","-","--operator-approved-api-key","--operator-approved-workspace"])
        self.rejects(["web-api-key-text",str(self.state),str(self.auth),"https://example.invalid","-","--operator-approved-live"])
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_live_launch_preflight_with_private_fake_key_no_prompt(self):
        import select
        from urllib.parse import parse_qs,urlsplit
        state=self.root/"live-state";state.mkdir(mode=0o700)
        auth=self.root/"live-auth";auth.mkdir(mode=0o700)
        key="opaque-test-only-not-a-real-provider-key"
        for name,doc in {
            "auth.json":{"accounts":{},"active":None,"api_keys":{"LOCAL_TEST_KEY":key}},
            "config.json":{"provider":"openai-chat","auth":"api_key","model":"example-model",
                           "api_base":"https://example.invalid/v1","api_key_env":"LOCAL_TEST_KEY"}
        }.items():
            p=auth/name;p.write_text(json.dumps(doc));p.chmod(0o600)
        self.rejects(["web-connected-text",str(state),str(auth),"https://example.invalid","-",
                      "--operator-approved-live"])
        self.proc=subprocess.Popen([BIN,"web-api-key-text",str(state),str(auth),"https://example.invalid","-",
                                    "--operator-approved-api-key"],stdin=subprocess.DEVNULL,stdout=subprocess.PIPE,
                                   stderr=subprocess.PIPE,text=True,env=self.env,cwd=self.home)
        self.assertTrue(select.select([self.proc.stdout],[],[],8)[0])
        address=urlsplit(self.proc.stdout.readline().strip())
        self.assertEqual(address.hostname,"127.0.0.1",self.proc.stderr.read() if self.proc.poll() is not None else "")
        self.port,self.token=address.port,parse_qs(address.query)["token"][0]
        row=self.request("/api/state")
        self.assertEqual(row["native_bound_mode"],"live")
        self.assertEqual(row["provider"],"openai-chat")
        self.assertIn("may bill",row["service"])
        self.assertEqual(self.request("/api/workbench/limits"),{"items":[]})
        self.assertNotIn(key,json.dumps(row))
        # Never send a prompt to this production-shaped launch.
        self.stop()
        self.assertFalse(self.peer.requests or self.refresh.requests)

    def test_credential_in_profile_metadata_rejected_before_storage(self):
        self.configure("openai-chat")
        self.write_config({"provider":"openai-chat","auth":"api_key","model":"offline-fixture",
                           "api_base":"https://example.invalid/v1/"+self.key,"api_key_env":"FIXTURE_CUSTOM_KEY"})
        self.rejects(["web-bound-workspace-fixture",str(self.state),str(self.auth),
                      str(self.workspace)], self.spec)
        self.assertFalse(self.peer.requests or self.refresh.requests)
        self.assertEqual(list(self.state.iterdir()),[])

    def test_actual_terminal_workspace_anthropic(self):
        self.configure("anthropic")
        self.script_raw([answer(self.provider,call={"operation":"create","path":"terminal.txt","text":"terminal"}),
                         answer(self.provider,"saved")])
        spec=self.root/"spec.json";spec.write_text(json.dumps(self.spec))
        r=subprocess.run([BIN,"terminal-bound-workspace-fixture",str(self.state),str(self.auth),
                          str(self.workspace),str(spec)],input="perform task\n/quit\n",capture_output=True,text=True,
                         env=self.env,cwd=self.home,timeout=15)
        self.assertEqual(r.returncode,0,r.stderr)
        self.assertIn("[Tool workspace_files finished]",r.stdout)
        self.assertIn("saved",r.stdout)
        self.check_wire(self.peer.requests)

    def test_actual_acp_chat(self):
        self.configure("openai-chat")
        self.script_raw([answer(self.provider,"ACP reply")])
        peer=acp.Peer(self)
        peer.init()
        sid=peer.new(self.workspace)
        self.assertEqual(peer.response(peer.prompt(sid,"do it"))["result"]["stopReason"],"end_turn")
        self.assertEqual("".join(u["content"]["text"] for u in acp.updates(peer,sid,"agent_message_chunk")),"ACP reply")
        self.check_wire(self.peer.requests)

    def test_acp_load_api_key_all_three_protocols(self):
        for provider in ("openai-responses", "openai-chat", "anthropic"):
            with self.subTest(provider=provider):
                self.configure(provider)
                filename=provider+"-acp.txt"
                before=len(self.peer.requests)
                self.script_raw([answer(provider,call={"operation":"create","path":filename,"text":"once"}),
                                 answer(provider,"saved"),answer(provider,"continued")])
                peer=acp.Peer(self)
                peer.init()
                sid=peer.new(self.workspace)
                self.assertEqual(peer.response(peer.prompt(sid,"create it"))["result"]["stopReason"],"end_turn")
                peer.close()
                resumed=acp.Peer(self)
                resumed.init()
                self.assertEqual(resumed.request("session/load",{"sessionId":sid,"cwd":str(self.workspace),"mcpServers":[]}),{})
                self.assertEqual(len(self.peer.requests)-before,2)
                self.assertEqual((self.workspace/filename).read_text(),"once")
                self.assertEqual([u["content"]["text"] for u in acp.updates(resumed,sid,"user_message_chunk")],["create it"])
                self.assertEqual([u["content"]["text"] for u in acp.updates(resumed,sid,"agent_message_chunk")],["saved"])
                self.assertEqual(acp.updates(resumed,sid,"tool_call_update")[0]["status"],"completed")
                self.assertEqual(resumed.response(resumed.prompt(sid,"continue"))["result"]["stopReason"],"end_turn")
                self.check_wire(self.peer.requests[before:])
                self.assertIn("create it",str(self.peer.requests[-1][2]))
                self.assertEqual(len(self.peer.requests)-before,3)
                resumed.close()

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"),"desktop executable not supplied")
    def test_actual_desktop_api_key_workspace(self):
        self.configure("openai-chat")
        self.script_raw([answer(self.provider,call={"operation":"create","path":"desktop.txt","text":"from desktop"}),
                         answer(self.provider,"done")])
        spec=self.root/"spec.json";spec.write_text(json.dumps(self.spec))
        env=dict(self.env,LD_LIBRARY_PATH=os.environ.get("FREEHAND_TAURI_LIBS",""))
        r=subprocess.run([os.environ["FREEHAND_TAURI_BIN"],"--bound-workspace-fixture",str(self.state),str(self.auth),
                          str(self.workspace),str(spec),"--headless-check"],capture_output=True,text=True,
                         env=env,cwd=self.home,timeout=15)
        self.assertEqual(r.returncode,0,r.stdout+r.stderr)
        self.assertEqual((self.workspace/"desktop.txt").read_text(),"from desktop")
        self.check_wire(self.peer.requests)


if __name__=="__main__":
    unittest.main()
