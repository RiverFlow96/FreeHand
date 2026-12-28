"""Incremental native Workbench SSE: local mock transport, no real provider."""
import json
import os
import subprocess
from urllib.parse import urlsplit,parse_qs
import time
import unittest
import lab_agent_contract as agent
from provider_contract import sse, msg, ready
from contract import BIN

def delta(text):
    return {"type":"response.output_text.delta","delta":text}

def drain(event):
    out=[]
    while not out or out[-1]["type"]!="idle":out.append(event())
    return out

class StreamingContract(unittest.TestCase):
    setUp=agent.AgentLabContract.setUp
    stop=agent.AgentLabContract.stop
    def start(self):
        if getattr(self,"mode",None)!="web-lab-process":
            return agent.AgentLabContract.start(self)
        env={**os.environ,"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"","OPENAI_API_KEY":"NEVER-SEND"}
        self.proc=subprocess.Popen([BIN,self.mode,str(self.root),str(self.fixture.port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=self.home,env=env)
        u=urlsplit(self.proc.stdout.readline().strip());self.assertEqual(u.hostname,"127.0.0.1")
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]
    tearDown=agent.AgentLabContract.tearDown
    request=agent.AgentLabContract.request
    create=agent.AgentLabContract.create
    page=agent.AgentLabContract.page
    message=agent.AgentLabContract.message
    wait_idle=agent.AgentLabContract.wait_idle
    stream=agent.AgentLabContract.stream
    files=agent.AgentLabContract.files

    def handle(self,h):
        self.script.pop(0)(h)

    @staticmethod
    def emit(h,*items):
        for item in items:
            h.wfile.write(sse(item));h.wfile.flush()

    @staticmethod
    def begin(h):
        h.send_response(200);h.send_header("Content-Type","text/event-stream");h.end_headers()

    def gated(self, h):
        self.begin(h)
        # Split a multibyte glyph across HTTP chunks; no partial invalid UTF-8.
        first=sse(delta("Hola 🦀"));i=first.index("🦀".encode())+1
        h.wfile.write(first[:i]);h.wfile.flush()
        time.sleep(.03)
        h.wfile.write(first[i:]);h.wfile.flush()
        self.emit(h,{"type":"response.reasoning_summary_text.delta","delta":"not public"})
        self.reached.set();self.release.wait(5)
        self.emit(h,delta(" mundo"),ready([msg("Hola 🦀 mundo")]))

    def test_live_delta_snapshot_and_final_exactly_once(self):
        sid=self.create();self.script=[self.gated]
        c,event=self.stream(sid,0)
        try:
            self.assertEqual(event()["type"],"hello")
            self.message(sid,"live")
            self.assertEqual(event()["type"],"user")
            e=event();self.assertEqual((e["type"],e["delta"],e["seq"]),("native_preview","Hola 🦀",1))
            p=self.page(sid)
            self.assertTrue(p["state"]["busy"])
            self.assertEqual(p["native_preview"],"Hola 🦀")
            self.assertEqual([x["type"] for x in p["history"]],["user"])
            d=self.root/"sessions"/sid
            self.assertNotIn("Hola",(d/"transcript.json").read_text())
            # Cursor 0 replays the durable user before the cumulative preview.
            c2,n=self.stream(sid,0)
            try:
                greeting=n();self.assertTrue(greeting["resumed"]);self.assertEqual(greeting["seq"],0)
                self.assertEqual(n()["type"],"user")
                snapshot=n();self.assertEqual(snapshot["text"],"Hola 🦀")
                self.assertEqual(snapshot["seq"],1)
                self.release.set()
                events=drain(n)
                self.assertEqual([x["type"] for x in events],["native_preview","native_preview","assistant","turn_end","idle"])
                self.assertEqual(events[0]["delta"]," mundo")
                self.assertTrue(events[1]["clear"])
                self.assertEqual(events[2]["text"],"Hola 🦀 mundo")
                self.assertEqual([x["seq"] for x in events],[1,1,2,3,4])
            finally:c2.close()
            self.assertEqual(drain(event),events)
        finally:c.close()
        page=self.page(sid)
        self.assertEqual(page["native_preview"],"")
        self.assertEqual([x["text"] for x in page["history"] if x["type"]=="assistant"],["Hola 🦀 mundo"])
        self.assertNotIn("not public",json.dumps(page))
        self.stop();self.start()
        self.assertEqual(self.page(sid)["history"],page["history"])
        self.assertEqual(self.page(sid)["seq"],4)

    def test_cancellation_drops_transient_text_without_replay(self):
        sid=self.create();self.script=[self.gated]
        c,event=self.stream(sid,0)
        try:
            event();self.message(sid,"cancel");event()
            self.assertEqual(event()["delta"],"Hola 🦀")
            self.request(f"/api/sessions/{sid}/interrupt",{})
            events=drain(event)
            self.assertTrue(events[0]["clear"])
            self.assertEqual(events[-2]["status"],"interrupted")
            self.release.set()
        finally:c.close()
        page=self.page(sid)
        self.assertEqual(page["native_preview"],"")
        self.assertFalse(any(x["type"]=="assistant" for x in page["history"]))

    def test_crash_discards_transient_text_and_resume_cursor(self):
        sid=self.create();self.script=[self.gated]
        c,event=self.stream(sid,0);event();self.message(sid,"crash");event();self.assertEqual(event()["delta"],"Hola 🦀");c.close()
        self.proc.kill();self.proc.communicate(timeout=5);self.release.set()
        self.start()
        p=self.page(sid)
        self.assertEqual(p["native_preview"],"")
        self.assertFalse(any(x["type"]=="assistant" for x in p["history"]))
        self.assertEqual(p["history"][-1]["status"],"interrupted")
        c,event=self.stream(sid,1)
        try:
            hello=event();self.assertFalse(hello["resumed"]);self.assertEqual(hello["snapshot"]["history"],p["history"])
        finally:c.close()

    def test_tool_output_live_before_exit_reconnect_and_final_result(self):
        self.stop();self.mode="web-lab-process";self.start();sid=self.create()
        call={"type":"function_call","name":"fixture_process","call_id":"proc","arguments":json.dumps({"operation":"progress","millis":1200,"text":"start 🦀","stderr":"finish"})}
        def first(h):
            self.begin(h);self.emit(h,ready([call]))
        def second(h):
            self.begin(h);self.emit(h,ready([msg("complete")]))
        self.script=[first,second]
        c,event=self.stream(sid,0)
        try:
            event();self.message(sid,"process");self.assertEqual(event()["type"],"user")
            self.assertEqual(event()["type"],"tool_start")
            e=event();self.assertEqual((e["type"],e["delta"]),("native_tool_preview","start 🦀"))
            page=self.page(sid);self.assertTrue(page["state"]["busy"])
            self.assertEqual(page["native_tool_preview"],"start 🦀")
            self.assertFalse(page["history"][-1]["done"])
            c2,n=self.stream(sid,e["seq"])
            try:
                self.assertTrue(n()["resumed"])
                self.assertEqual(n()["text"],"start 🦀")
                ev=drain(n)
                self.assertEqual([x.get("delta") for x in ev if x["type"]=="native_tool_preview"],["finish"])
                result=json.loads(next(x["output"] for x in ev if x["type"]=="tool_end"))
                self.assertEqual((result["stdout"],result["stderr"]),("start 🦀","finish"))
                self.assertEqual(result["status"],"exited")
            finally:c2.close()
        finally:c.close()
        self.assertEqual(self.page(sid)["native_tool_preview"],"")

    def test_tool_round_clears_preview_then_new_round(self):
        sid=self.create()
        call={"type":"function_call","name":"fixture_echo","call_id":"a","arguments":'{"text":"tool-result"}'}
        def first(h):
            self.begin(h);self.emit(h,delta("working"),ready([msg("working"),call]))
        def second(h):
            self.begin(h);self.emit(h,delta("done"),ready([msg("done")]))
        self.script=[first,second]
        c,event=self.stream(sid,0)
        try:
            event();self.message(sid,"tools")
            ev=drain(event)
            self.assertEqual([x["type"] for x in ev],["user","native_preview","native_preview","assistant","tool_start","tool_end","native_preview","native_preview","assistant","turn_end","idle"])
            self.assertEqual([x["text"] for x in ev if x["type"]=="assistant"],["working","done"])
            self.assertEqual([x["output"] for x in ev if x["type"]=="tool_end"],["tool-result"])
        finally:c.close()
        self.assertEqual(self.page(sid)["native_preview"],"")

if __name__=="__main__": unittest.main(verbosity=2)
