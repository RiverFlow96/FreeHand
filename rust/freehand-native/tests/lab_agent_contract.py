"""End-to-end native Workbench agent against an explicitly local synthetic provider."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest
from urllib.parse import urlsplit,parse_qs
from freehand.runtime.providers import Responses
from freehand.control import history
from provider_contract import Fixture,send
from contract import BIN


def reply(text="",calls=(),refused=False):
    output=[{"type":"function_call","call_id":i,"name":n,"arguments":a} for i,n,a in calls]
    if text or refused:
        output.insert(0,{"type":"message","role":"assistant","content":[{"type":"refusal","refusal":"rejected-text"}] if refused else [{"type":"output_text","text":text}]})
    return {"status":"completed","output":output,"model":"offline-fixture","usage":{"input_tokens":15,"output_tokens":2}}


class AgentLabContract(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.root=Path(self.tmp.name)/"lab";self.home=Path(self.tmp.name)/"home";self.home.mkdir()
        self.reached=threading.Event();self.release=threading.Event()
        self.script=[]
        self.fixture=Fixture(self.handle)
        self.start()
    def handle(self,h):
        if not self.script:
            send(h,b'{"error":"unexpected"}',status=500,ctype="application/json");return
        v=self.script.pop(0)
        if v=="wait":
            self.reached.set();self.release.wait(5)
            v=reply("released")
        send(h,json.dumps(v).encode(),ctype="application/json")
    def start(self):
        env={**os.environ,"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"","OPENAI_API_KEY":"NEVER-SEND"}
        self.proc=subprocess.Popen([BIN,"web-lab-agent",str(self.root),str(self.fixture.port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=self.home,env=env)
        u=urlsplit(self.proc.stdout.readline().strip());self.assertEqual(u.hostname,"127.0.0.1")
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]
    def stop(self):
        if self.proc.poll() is None:self.proc.terminate()
        self.proc.communicate(timeout=5)
    def tearDown(self):
        self.release.set();self.stop();self.fixture.close();self.assertEqual(list(self.home.iterdir()),[]);self.tmp.cleanup()
    def request(self,path,body=None,expected=200,auth=True,headers=None):
        h={"Authorization":"Bearer "+self.token} if auth else {}
        if body is not None:h["Content-Type"]="application/json"
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request("GET" if body is None else "POST",path,body=None if body is None else json.dumps(body),headers=h)
            r=c.getresponse();raw=r.read();self.assertEqual(r.status,expected,raw)
            return json.loads(raw)
        finally:c.close()
    def create(self):
        return self.request("/api/sessions",{"no_project":True})["id"]
    def page(self,s):
        return self.request(f"/api/sessions/{s}?history=recent")
    def message(self,s,text,**kw):
        return self.request(f"/api/sessions/{s}/message",{"text":text,"mode":"steer"},**kw)
    def wait_idle(self,s):
        deadline=time.monotonic()+7
        while time.monotonic()<deadline:
            p=self.page(s)
            if not p["state"]["busy"]:return p
            time.sleep(.025)
        self.fail("agent did not become idle")
    def stream(self,s,after):
        ticket=self.page(s)["asset_ticket"]
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        c.request("GET",f"/api/sessions/{s}/events?after={after}&ticket={ticket}")
        r=c.getresponse();self.assertEqual(r.status,200)
        def event():
            seq=r.readline().decode().strip();line=r.readline();self.assertTrue(line.startswith(b"data: "),line)
            self.assertEqual(r.readline(),b"\n");result=json.loads(line[6:])
            self.assertEqual(int(seq[4:]),result["seq"]);return result
        return c,event
    def files(self,s):
        d=self.root/"sessions"/s
        raw=(d/"transcript.json").read_bytes()
        self.assertEqual(raw,(d/".state/transcript.last_good.json").read_bytes())
        m=json.loads((d/".state/meta.json").read_text())
        self.assertEqual(m["transcript_sha"],hashlib.sha256(raw).hexdigest())
        self.assertEqual((m["model_calls"],m["bash_calls"]),(0,0))
        self.assertFalse((d/".state/native-turn.pending.json").exists())
        return d,json.loads(raw)["items"],m

    def test_tools_history_events_and_restart(self):
        s=self.create();c,event=self.stream(s,0)
        self.assertEqual(event()["type"],"hello")
        self.script=[reply("calculating",[("a","fixture_add",'{"a":2,"b":3}'),("b","fixture_echo",'{"text":"hello 🔥"}')]),reply("done")]
        self.assertEqual(self.message(s,"calculate")["result"],"started")
        events=[]
        while not events or events[-1]["type"]!="idle":events.append(event())
        c.close()
        self.assertEqual([e["type"] for e in events],["user","assistant","tool_start","tool_end","tool_start","tool_end","assistant","turn_end","idle"])
        self.assertEqual([e["seq"] for e in events],list(range(1,10)))
        self.assertEqual([e["output"] for e in events if e["type"]=="tool_end"],["5","hello 🔥"])
        page=self.page(s);self.assertEqual(page["seq"],9)
        self.assertEqual([e["name"] for e in page["history"] if e["type"]=="tool"],["fixture_add","fixture_echo"])
        d,items,m=self.files(s)
        self.assertEqual(m["native_event_seq"],9);self.assertEqual(m["fixture_rounds"],2)
        self.assertEqual(Responses().open_calls(items),[])
        # The original journal parser ignores the intentionally synthetic tool names; text is unchanged.
        old=history(d,image_offset=0)
        self.assertEqual([e["text"] for e in old if e["type"] in ("user","assistant")],[e["text"] for e in page["history"] if e["type"] in ("user","assistant")])
        self.stop();self.start()
        reopened=self.page(s);self.assertEqual(reopened["history"],page["history"]);self.assertEqual(reopened["seq"],9)
        c,event=self.stream(s,2);hello=event();c.close()
        self.assertFalse(hello["resumed"]);self.assertEqual(hello["snapshot"]["history"],page["history"])
        self.script=[reply("followup")];self.message(s,"again");end=self.wait_idle(s)
        self.assertEqual(end["seq"],13)
        self.assertEqual(Responses().open_calls(self.fixture.requests[-1][2]["input"]),[])
        self.assertEqual(len(self.fixture.requests),3)

    def test_cancel_and_competing_turn(self):
        s=self.create()
        self.script=[reply("first",[("a","fixture_echo",'{"text":"safe"}')]),"wait"]
        self.message(s,"stop after first")
        self.assertTrue(self.reached.wait(3))
        self.assertTrue(self.page(s)["state"]["busy"])
        live=self.page(s)
        self.assertEqual([e["type"] for e in live["history"]],["user","assistant","tool"])
        self.assertEqual(live["history"][-1]["output"],"safe")
        self.assertEqual(live["seq"],4) # user, assistant, tool intent and result are already durable
        self.message(s,"duplicate",expected=409)
        if os.name=="posix":
            import fcntl
            with (self.root/"sessions"/s/".state/session.lock").open("r+") as f:
                with self.assertRaises(BlockingIOError):fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
        self.request(f"/api/sessions/{s}/interrupt",{},expected=403,auth=False)
        self.assertEqual(self.request(f"/api/sessions/{s}/interrupt",{})["result"],"stopping")
        p=self.wait_idle(s);self.release.set()
        self.assertEqual(p["history"][-1]["status"],"interrupted")
        self.assertEqual([e["type"] for e in p["history"]].count("tool"),1)
        _,items,m=self.files(s);self.assertEqual(Responses().open_calls(items),[])
        self.assertEqual(m["fixture_tool_calls"],1)

    def test_process_crash_retains_completed_round_without_replay(self):
        s=self.create();self.script=[reply("first",[("a","fixture_add",'{"a":2,"b":3}')]),"wait"]
        self.message(s,"interrupted by crash")
        self.assertTrue(self.reached.wait(3))
        self.proc.kill();self.proc.communicate(timeout=5);self.release.set()
        self.start();page=self.page(s)
        self.assertFalse(page["state"]["busy"]);self.assertEqual(page["history"][-1]["status"],"interrupted");self.assertEqual(page["seq"],7)
        self.assertEqual([e["type"] for e in page["history"]].count("tool"),1)
        _,items,_=self.files(s);self.assertEqual(Responses().open_calls(items),[])
        self.assertEqual(len(self.fixture.requests),2)
        self.script=[reply("new")];self.message(s,"new request");page=self.wait_idle(s)
        self.assertEqual([e["text"] for e in page["history"] if e["type"]=="user"],["interrupted by crash","new request"])
        self.assertEqual(len(self.fixture.requests),3)

    def test_external_edit_conflict_leaves_user_files_untouched(self):
        s=self.create();self.script=["wait"];self.message(s,"external conflict")
        self.assertTrue(self.reached.wait(3))
        d=self.root/"sessions"/s
        changed=b'{"items":[{"role":"user","content":"external edit"}]}'
        (d/"transcript.json").write_bytes(changed)
        self.release.set()
        p=self.wait_idle(s)
        self.assertEqual((d/"transcript.json").read_bytes(),changed)
        rows=[json.loads(x) for x in (d/"log/journal.jsonl").read_text().splitlines()]
        self.assertEqual([r["kind"] for r in rows],["user"])
        self.assertEqual(p["seq"],1)
        c,event=self.stream(s,0);hello=event();c.close()
        self.assertIn("checkpoint failed",hello["problem"])

    def test_refusal_discards_rejected_output(self):
        s=self.create();self.script=[reply("first",[("a","fixture_add",'{"a":2,"b":3}')]),reply(calls=[("bad","fixture_echo",'{"text":"no"}')],refused=True)]
        self.message(s,"refused");p=self.wait_idle(s)
        self.assertEqual(p["history"][-1]["status"],"stopped_refusal")
        _,items,m=self.files(s);self.assertNotIn("rejected-text",json.dumps(items));self.assertNotIn('"bad"',json.dumps(items))
        self.assertEqual(m["fixture_tool_calls"],1);self.assertEqual(len(self.fixture.requests),2)

if __name__=="__main__":unittest.main()
