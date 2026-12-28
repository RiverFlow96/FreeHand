"""Actual Workbench HTTP + synthetic local TLS WebSocket. No real model or account."""
import http.client
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import threading
import time
import unittest
from urllib.parse import urlsplit,parse_qs

import tls_contract as tls
from websocket_contract import handshake,read,frame,event
import websocket_contract as wscontract
import lab_agent_contract as agentlab
from provider_contract import msg,sse,ready
from contract import BIN


class WsLabContract(unittest.TestCase):
    setUpClass=classmethod(tls.TLSContract.setUpClass.__func__)
    tearDownClass=classmethod(tls.TLSContract.tearDownClass.__func__)
    request=agentlab.AgentLabContract.request
    create=agentlab.AgentLabContract.create
    page=agentlab.AgentLabContract.page
    wait_idle=agentlab.AgentLabContract.wait_idle
    stream=agentlab.AgentLabContract.stream
    files=agentlab.AgentLabContract.files
    created=staticmethod(wscontract.WebSocketContract.created)
    completed=staticmethod(wscontract.WebSocketContract.completed)
    ack=staticmethod(wscontract.WebSocketContract.ack)
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(prefix="ws-workbench-")
        self.root=Path(self.tmp.name)/"lab";self.home=Path(self.tmp.name)/"home";self.home.mkdir()
        self.received=[];self.steers=[];self.reached=threading.Event();self.release=threading.Event()
        self.peer=None;self.proc=None
    def start(self,fn=None):
        if fn:
            self.peer=tls.TLSFixture(fn,self.d/"server.pem",self.d/"server.key")
        spec={"base":self.peer.origin+"/v1","approved_origin":self.peer.origin,"ca_pem":self.ca}
        env={"PATH":"","HOME":str(self.home),"LANG":"C.UTF-8","OPENAI_API_KEY":"ENV-NEVER-SEND","HTTPS_PROXY":"http://127.0.0.1:1"}
        self.proc=subprocess.Popen([BIN,"web-lab-ws",str(self.root)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=self.home,env=env)
        self.proc.stdin.write(json.dumps(spec));self.proc.stdin.close();self.proc.stdin=None
        u=urlsplit(self.proc.stdout.readline().strip())
        self.assertEqual(u.hostname,"127.0.0.1",self.proc.stderr.read() if self.proc.poll() is not None else "")
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]
    def stop(self):
        if self.proc and self.proc.poll() is None:self.proc.terminate();self.proc.communicate(timeout=5)
        self.proc=None
    def tearDown(self):
        self.release.set()
        self.stop()
        if self.peer:self.peer.close()
        self.assertEqual(list(self.home.iterdir()),[])
        self.tmp.cleanup()
    def message(self,s,text,mode="steer",**kw):
        return self.request(f"/api/sessions/{s}/message",{"text":text,"mode":mode},**kw)
    def read_create(self,h):
        handshake(h);op,raw=read(h);assert op==1
        request=json.loads(raw);assert request["model"]=="offline-fixture"
        assert request["type"]=="response.create";assert "authorization" not in h.headers
        self.received.append(request)
        return request
    def read_steer(self,h):
        op,raw=read(h);assert op==1
        value=json.loads(raw);assert value["type"]=="response.steer"
        self.steers.append(value);return value
    def wait_until(self,predicate,seconds=5):
        deadline=time.monotonic()+seconds
        while time.monotonic()<deadline:
            value=predicate()
            if value:return value
            time.sleep(.02)
        self.fail("condition did not arrive")
    def raw(self,s):
        d=self.root/"sessions"/s
        return (json.loads((d/"transcript.json").read_text())["items"],
                json.loads((d/".state/meta.json").read_text()),
                [json.loads(line) for line in (d/"log/events.jsonl").read_text().splitlines()] if (d/"log/events.jsonl").exists() else [])
    def texts(self,items,role):
        return [p["text"] for it in items if it.get("role")==role for p in it.get("content",[]) if isinstance(p,dict) and "text" in p]

    def test_live_assistant_delta_before_ws_terminal_and_reconnect(self):
        def peer(h):
            self.read_create(h);self.created(h,"a")
            event(h,{"type":"response.output_text.delta","delta":"first 🦀"})
            event(h,{"type":"response.reasoning_summary_text.delta","delta":"hidden"})
            self.reached.set();self.release.wait(4)
            event(h,{"type":"response.output_text.delta","delta":" second"})
            self.completed(h,"a",[msg("first 🦀 second")],12)
        self.start(peer);sid=self.create();c,next_event=self.stream(sid,0)
        try:
            next_event();self.message(sid,"stream");next_event()
            e=next_event();self.assertEqual(e["delta"],"first 🦀")
            p=self.page(sid);self.assertEqual(p["native_preview"],"first 🦀")
            c2,n=self.stream(sid,e["seq"])
            try:
                self.assertTrue(n()["resumed"])
                self.assertEqual(n()["text"],"first 🦀")
                self.release.set()
                ev=[]
                while not ev or ev[-1]["type"]!="idle":ev.append(n())
                self.assertEqual([x.get("delta") for x in ev if "delta" in x],[" second"])
                self.assertEqual([x["text"] for x in ev if x["type"]=="assistant"],["first 🦀 second"])
                self.assertTrue(any(x.get("clear") for x in ev))
            finally:c2.close()
        finally:c.close()
        self.assertEqual(self.page(sid)["native_preview"],"")
        self.assertNotIn("hidden",json.dumps(self.page(sid)))
        self.assertEqual(self.texts(self.raw(sid)[0],"assistant"),["first 🦀 second"])

    def test_live_assistant_delta_after_https_fallback(self):
        def peer(h):
            if h.command=="GET":
                tls.send(h,b"{}",status=403,ctype="application/json");return
            self.received.append(self.peer.requests[-1][2])
            first=sse({"type":"response.output_text.delta","delta":"fallback live"})
            last=sse(ready([msg("fallback live")]))
            h.send_response(200);h.send_header("Content-Type","text/event-stream");h.send_header("Content-Length",str(len(first)+len(last)));h.end_headers()
            h.wfile.write(first);h.wfile.flush()
            self.reached.set();self.release.wait(4)
            h.wfile.write(last);h.wfile.flush()
        self.start(peer);sid=self.create();c,n=self.stream(sid,0)
        try:
            n();self.message(sid,"fallback");n()
            e=n();self.assertEqual(e["delta"],"fallback live")
            self.assertEqual(self.page(sid)["native_preview"],"fallback live")
            self.release.set()
            ev=[]
            while not ev or ev[-1]["type"]!="idle":ev.append(n())
            self.assertEqual([x["text"] for x in ev if x["type"]=="assistant"],["fallback live"])
        finally:c.close()
        self.assertEqual(self.page(sid)["native_preview"],"")
        self.assertEqual(len(self.received),1)

    def test_live_steering_queue_then_new_turn_and_sse(self):
        def peer(h):
            req=self.read_create(h)
            if len(self.received)==1:
                self.created(h,"a");self.reached.set()
                steer=self.read_steer(h);self.ack(h,"a")
                self.completed(h,"a",[msg("first")],11)
                self.created(h,"b");self.completed(h,"b",[msg("continued")],22)
            else:
                self.created(h,"c");self.completed(h,"c",[msg("queued-response")],33)
        self.start(peer);s=self.create()
        conn,next_event=self.stream(s,0)
        try:
            self.assertEqual(next_event()["type"],"hello")
            self.assertEqual(self.message(s,"initial")["result"],"started")
            self.assertTrue(self.reached.wait(2))
            self.assertTrue(self.page(s)["state"]["steer"])
            # Queue first, so it cannot race with the fast completion.
            queued=self.message(s,"after turn","queue");self.assertEqual(queued["result"],"queued")
            steer=self.message(s,"change now");self.assertEqual(steer["result"],"queued")
            events=[];deadline=time.monotonic()+6
            while time.monotonic()<deadline:
                e=next_event();events.append(e)
                if e["type"]=="idle" and not e["state"].get("queued_messages") and len(self.received)==2:break
            self.assertIn("queue_changed",[e["type"] for e in events])
            user_events=[e for e in events if e["type"]=="user"]
            self.assertEqual([e["text"] for e in user_events],["initial","change now","after turn"])
            self.assertEqual(user_events[1]["queue_id"],steer["queue_id"])
            self.assertEqual(user_events[2]["queue_id"],queued["queue_id"])
            p=self.wait_idle(s);self.assertEqual(p["state"]["queued_messages"],[])
            items,meta,_=self.raw(s)
            self.assertEqual(self.texts(items,"user"),["initial","change now","after turn"])
            self.assertEqual(self.texts(items,"assistant"),["first","continued","queued-response"])
            self.assertEqual(self.steers,[{"type":"response.steer","previous_response_id":"a","input":"change now"}])
            self.assertEqual(len(self.peer.requests),2)
            self.assertEqual(meta["native_ws_ingress"],[])
            self.assertEqual(json.loads((self.root/"sessions"/s/".state/native-steering.json").read_text()),[])
        finally:conn.close()

    def test_tool_terminal_defer_is_added_after_tool_result_and_usage(self):
        call={"type":"function_call","call_id":"tool_a","name":"fixture_echo","arguments":json.dumps({"text":"unique-tool-test"})}
        def peer(h):
            req=self.read_create(h)
            if len(self.received)==1:
                self.created(h,"a");self.reached.set();self.read_steer(h);self.ack(h,"a")
                self.completed(h,"a",[call],15)
            else:
                self.created(h,"b");self.completed(h,"b",[msg("finished")],25)
        self.start(peer);s=self.create();self.message(s,"tool request");self.assertTrue(self.reached.wait(2))
        self.assertEqual(self.message(s,"after tool")["result"],"queued")
        p=self.wait_idle(s);self.assertEqual(p["state"]["queued_messages"],[])
        items,meta,_=self.raw(s)
        self.assertEqual(len(self.received),2)
        wire=self.received[1]["input"]
        out=next(i for i,x in enumerate(wire) if x.get("type")=="function_call_output")
        self.assertEqual(wire[out]["output"],"unique-tool-test")
        self.assertEqual(wire[out+1]["content"][0]["text"],"after tool")
        self.assertEqual(sum(it.get("type")=="function_call_output" for it in items),1)
        self.assertEqual(self.texts(items,"user"),["tool request","after tool"])
        self.assertEqual([u["input_tokens"] for u in meta["fixture_usage"]],[15,25])
        self.assertEqual(meta["fixture_tool_calls"],1)
        self.assertEqual(meta["native_ws_ingress"],[])

    def test_crash_after_steer_keeps_ingress_and_blocks_replay(self):
        def peer(h):
            self.read_create(h);self.created(h,"a");self.reached.set()
            self.read_steer(h);self.release.wait(3)
        self.start(peer);s=self.create();self.message(s,"initial");self.assertTrue(self.reached.wait(2))
        queued=self.message(s,"maybe delivered")
        self.wait_until(lambda:self.steers)
        self.stop()
        self.release.set();self.start()
        p=self.page(s);self.assertFalse(p["state"]["busy"])
        self.assertEqual(p["state"]["queued_messages"][0]["id"],queued["queue_id"])
        self.assertEqual(self.message(s,"do not replay",expected=409)["code"],"refused")
        self.assertEqual(self.request(f"/api/sessions/{s}/unqueue",{"queue_id":queued["queue_id"]},expected=409)["code"],"refused")
        self.assertEqual(len(self.received),1)

    def test_queued_ack_survives_restart_and_can_be_withdrawn(self):
        def peer(h):
            self.read_create(h);self.created(h,"a");self.reached.set();self.release.wait(3)
        self.start(peer);s=self.create();self.message(s,"initial");self.assertTrue(self.reached.wait(2))
        q=self.message(s,"queued but unsent","queue")
        _,meta,_=self.raw(s)
        self.assertEqual(meta["native_ws_ingress"][0]["id"],q["queue_id"])
        self.stop();self.release.set();self.start()
        p=self.page(s);self.assertFalse(p["state"]["busy"])
        self.assertEqual(p["state"]["queued_messages"][0]["text"],"queued but unsent")
        result=self.request(f"/api/sessions/{s}/unqueue",{"queue_id":q["queue_id"]})
        self.assertEqual(result["state"]["queued_messages"],[])
        self.assertEqual(len(self.received),1)

    def test_unauthorized_requests_never_start_or_queue(self):
        self.start(lambda h:self.fail("unexpected provider call"));s=self.create()
        self.message(s,"unauthorized",auth=False,expected=403)
        self.message(s,"cross origin",headers={"Origin":"https://evil.invalid"},expected=403)
        self.assertEqual(self.peer.requests,[])
        self.assertEqual(self.page(s)["state"]["queued_messages"],[])

    def test_cancelled_steer_is_retained_and_not_automatically_replayed(self):
        def peer(h):
            self.read_create(h);self.created(h,"a");self.reached.set();self.read_steer(h);self.release.wait(3)
        self.start(peer);s=self.create();self.message(s,"initial")
        self.assertTrue(self.reached.wait(2))
        q=self.message(s,"possibly delivered");self.wait_until(lambda:self.steers)
        self.request(f"/api/sessions/{s}/interrupt",{})
        p=self.wait_idle(s)
        self.assertEqual(p["state"]["queued_messages"][0]["id"],q["queue_id"])
        self.assertEqual(len(self.peer.requests),1)
        self.assertEqual(self.message(s,"repeat forbidden",expected=409)["code"],"refused")

    def test_queue_withdraw_is_safe_before_provider_reads_it(self):
        def peer(h):
            self.read_create(h);self.created(h,"a");self.reached.set();self.release.wait(3)
            self.completed(h,"a",[msg("done")])
        self.start(peer);s=self.create();self.message(s,"initial");self.assertTrue(self.reached.wait(2))
        q=self.message(s,"take back","queue")
        result=self.request(f"/api/sessions/{s}/unqueue",{"queue_id":q["queue_id"]})
        self.assertEqual(result["state"]["queued_messages"],[])
        self.release.set();p=self.wait_idle(s);self.assertEqual(p["state"]["queued_messages"],[])
        self.assertEqual(len(self.received),1)

    def test_https_fallback_sticky_across_workbench_turns(self):
        def peer(h):
            if h.command=="GET":tls.send(h,b"{}",status=403,ctype="application/json")
            else:
                self.reached.set();self.release.wait(2)
                tls.send(h,sse(ready([msg("HTTP response")])))
        self.start(peer);s=self.create();self.message(s,"initial");self.assertTrue(self.reached.wait(2))
        self.message(s,"second","queue");self.release.set()
        self.wait_until(lambda:len(self.peer.requests)==3)
        p=self.wait_idle(s);self.assertEqual(p["state"]["queued_messages"],[])
        self.assertEqual([r[2] is None for r in self.peer.requests],[True,False,False])
        items,meta,_=self.raw(s);self.assertEqual(meta["native_ws_off"],True)
        self.assertEqual(self.texts(items,"user"),["initial","second"])

    def test_two_sessions_independent_and_no_cross_delivery(self):
        reached=[threading.Event(),threading.Event()]
        def peer(h):
            req=self.read_create(h);text=req["input"][-1]["content"][0]["text"]
            n=int(text[-1]);self.created(h,f"r{n}");reached[n].set()
            steer=self.read_steer(h);self.ack(h,f"r{n}",aid=f"s{n}")
            self.completed(h,f"r{n}",[msg(text)])
            self.created(h,f"next{n}");self.completed(h,f"next{n}",[msg(steer["input"])])
        self.start(peer);sessions=[self.create(),self.create()]
        for n,s in enumerate(sessions):self.message(s,f"session{n}")
        for r in reached:self.assertTrue(r.wait(2))
        for n,s in enumerate(sessions):self.message(s,f"steer{n}")
        for n,s in enumerate(sessions):
            self.wait_idle(s);items,_,_=self.raw(s)
            self.assertEqual(self.texts(items,"user"),[f"session{n}",f"steer{n}"])
            self.assertEqual(self.texts(items,"assistant"),[f"session{n}",f"steer{n}"])
        self.assertEqual(len(self.received),2)

if __name__=="__main__":unittest.main(verbosity=2)
