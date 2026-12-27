"""Differential wire/HTTP tests against a local fake Responses endpoint.
No credentials, DNS, external routes or real model calls."""
from __future__ import annotations
import io
import http.client
from urllib.parse import parse_qs,urlsplit
import json
import os
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from freehand.runtime import providers
from contract import BIN


def sse(event):
    return b"data: "+json.dumps(event,ensure_ascii=False).encode()+b"\n\n"

def msg(text):
    return {"type":"message","role":"assistant","id":"msg1","phase":"final_answer","content":[{"type":"output_text","text":text}],"status":"completed"}

def ready(events=None):
    return {"type":"response.completed","response":{"status":"completed","output":events or [],"model":"offline-fixture",
        "usage":{"input_tokens":123,"input_tokens_details":{"cached_tokens":100},"output_tokens":13,"output_tokens_details":{"reasoning_tokens":5}}}}


class Fixture:
    def __init__(self,fn):
        self.requests=[]
        class H(BaseHTTPRequestHandler):
            def log_message(inner,*_):pass
            def do_POST(inner):
                body=json.loads(inner.rfile.read(int(inner.headers["content-length"])))
                self.requests.append((inner.path,dict(inner.headers),body))
                try:fn(inner)
                except (BrokenPipeError,ConnectionResetError,OSError):pass
        self.server=ThreadingHTTPServer(("127.0.0.1",0),H)
        self.server.daemon_threads=True
        self.thread=threading.Thread(target=self.server.serve_forever,daemon=True)
        self.thread.start()
        self.port=self.server.server_address[1]
    def close(self):
        self.server.shutdown();self.server.server_close();self.thread.join(timeout=2)


def send(h,body,status=200,ctype="text/event-stream",headers=None,delays=False):
    h.send_response(status)
    if ctype:h.send_header("Content-Type",ctype)
    for k,v in (headers or {}).items():h.send_header(k,v)
    h.end_headers()
    if delays:
        for i in range(0,len(body),7):
            h.wfile.write(body[i:i+7]);h.wfile.flush()
    else:h.wfile.write(body);h.wfile.flush()


class ProviderContract(unittest.TestCase):
    def setUp(self):
        self.home=tempfile.TemporaryDirectory(prefix="native-provider-")
        self.env={**os.environ,"HOME":self.home.name,"USERPROFILE":self.home.name,"FREEHAND_HOME":self.home.name,"PATH":""}
        # A hostile proxy value and fake env credentials cannot be used by the native fixture.
        self.env.update({"HTTP_PROXY":"http://127.0.0.1:1","ALL_PROXY":"http://127.0.0.1:1","NO_PROXY":"","OPENAI_API_KEY":"NEVER-SEND-SYNTHETIC"})
    def tearDown(self):
        self.assertEqual(list(Path(self.home.name).iterdir()),[])
        self.home.cleanup()
    def invoke(self,fn,*,stream=True,idle=1000,total=3000,cancel=0,model="offline-fixture",ok=True):
        f=Fixture(fn)
        try:
            body={"model":model,"instructions":"Local test","input":[{"role":"user","content":"test"}],"tools":[],"stream":stream,"store":False}
            started=time.monotonic()
            proc=subprocess.run([BIN,"provider-fixture",str(f.port),str(idle),str(total),str(cancel)],input=json.dumps(body),text=True,capture_output=True,timeout=5,cwd=self.home.name,env=self.env)
            elapsed=time.monotonic()-started
            self.assertEqual(proc.returncode==0,ok,proc.stderr)
            out=json.loads(proc.stdout)
            if f.requests:
                self.assertEqual(len(f.requests),1)
                path,headers,received=f.requests[0]
                self.assertEqual(path,"/v1/responses")
                self.assertEqual(received,body)
                self.assertNotIn("Authorization",headers)
                self.assertNotIn("Proxy-Authorization",headers)
            return out,elapsed,len(f.requests)
        finally:f.close()

    def compare(self,raw,response=None):
        events=[]
        expected=response if response is not None else providers.read_stream(io.BytesIO(raw),lambda k,d:events.append([k,d]))
        digest=providers.Responses().digest(expected)
        result,_,_=self.invoke(lambda h:send(h,raw,delays=True) if response is None else send(h,raw,ctype="application/json"),stream=True)
        self.assertEqual(result["response"],expected)
        self.assertEqual(result["events"],events)
        self.assertEqual(result["digest"],dict(zip(("kept","calls","text"),digest)))

    def test_segmented_unicode_replayed_indices_and_usage(self):
        items=[{"type":"response.output_item.done","output_index":1,"item":msg("old")},
               {"type":"response.output_item.done","item":msg("unindexed")},
               {"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs","summary":[],"encrypted_content":"ciphertext","ignored":True}},
               {"type":"response.output_item.done","output_index":1,"item":msg("Hola 🌄")},
               {"type":"response.output_item.done","output_index":5,"item":{"type":"function_call","id":"fc","call_id":"call1","name":"bash","arguments":"{}","status":"completed"}},
               ready()]
        raw=b": heartbeat\r\n\r\ndata: malformed\n\n"+b"".join(sse(i) for i in items)
        self.compare(raw)
    def test_multiline_sse_missing_type_and_eof_final_line(self):
        terminal=ready([msg("second")])
        raw=b"event: response.output_text.delta\r\ndata: {\r\ndata: \"delta\": \"hi\"}\r\n\r\n"+sse(terminal).rstrip(b"\n")
        self.compare(raw)
    def test_plain_json_ignored_stream(self):
        response=ready([msg("plain")])["response"]
        self.compare(json.dumps(response).encode(),response=response)
    def test_errors_status_retry_redirect_and_incomplete(self):
        for raw,kind in [(sse({"type":"error","code":"busy","error":{"retry_after_ms":250}}),"StreamFailure"),
                         (sse({"type":"response.failed","response":{"error":{"code":"bad","message":"problem"}}}),"StreamFailure"),
                         (sse({"type":"response.output_text.delta","delta":"partial"}),"StreamInterrupted"),
                         (b"data: [DONE]\n\n","StreamInterrupted")]:
            res,_,_=self.invoke(lambda h:send(h,raw),ok=False)
            self.assertEqual(res["kind"],kind)
            if b"retry_after_ms" in raw:self.assertEqual(res["retry_after"],0.25)
        res,_,_=self.invoke(lambda h:send(h,b'{"error":{"code":"rate_limit"}}',status=429,ctype="application/json",headers={"Retry-After":"2"}),ok=False)
        self.assertEqual((res["kind"],res["status"],res["retry_after"]),("HTTPStatusError",429,2.0))
        res,_,_=self.invoke(lambda h:send(h,b"",status=302,headers={"Location":"https://example.invalid/blocked"}),ok=False)
        self.assertEqual(res["status"],302)
        res,_,_=self.invoke(lambda h:send(h,b'{"status":"in_progress","output":[]}',ctype="application/json"),ok=False)
        self.assertEqual(res["kind"],"StreamInterrupted")
        self.compare(sse({"type":"response.incomplete","response":{"status":"incomplete","output":[msg("part")],"incomplete_details":{"reason":"max_output_tokens"}}}))
    def test_cancel_and_keepalive_deadline(self):
        def wait(h):
            time.sleep(0.4);send(h,sse(ready([msg("late")])))
        res,elapsed,_=self.invoke(wait,cancel=30,idle=1000,ok=False)
        self.assertEqual(res["kind"],"Cancelled");self.assertLess(elapsed,0.5)
        res,elapsed,_=self.invoke(wait,idle=60,ok=False)
        self.assertEqual(res["kind"],"Timeout");self.assertLess(elapsed,0.5)
        def beats(h):
            h.send_response(200);h.send_header("Content-Type","text/event-stream");h.end_headers()
            for _ in range(40):
                h.wfile.write(b': ping\n\n');h.wfile.flush();time.sleep(0.02)
        res,elapsed,_=self.invoke(beats,idle=75,total=2500,ok=False)
        self.assertEqual(res["kind"],"StreamStalled");self.assertLess(elapsed,0.8)
    def test_lab_provider_replays_context_and_refuses_tools(self):
        calls=[]
        def respond(h):
            calls.append(1)
            if len(calls)==2:
                item={"type":"function_call","call_id":"do-not-run","name":"bash","arguments":"{}"}
                send(h,sse(ready([item])));return
            send(h,sse({"type":"response.output_text.delta","delta":"fixture ✓"})+sse(ready([msg("fixture ✓")])))
        fixture=Fixture(respond)
        root=Path(self.home.name)/"lab"
        proc=subprocess.Popen([BIN,"web-lab-provider",str(root),str(fixture.port)],cwd=self.home.name,env=self.env,
                              stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        try:
            u=urlsplit(proc.stdout.readline().strip());token=parse_qs(u.query)["token"][0]
            def call(path,body=None,status=200):
                c=http.client.HTTPConnection("127.0.0.1",u.port,timeout=5)
                try:
                    c.request("POST" if body is not None else "GET",path,body=json.dumps(body) if body is not None else None,
                              headers={"Authorization":"Bearer "+token,"Content-Type":"application/json"})
                    r=c.getresponse();raw=r.read();self.assertEqual(r.status,status,raw);return json.loads(raw)
                finally:c.close()
            sid=call("/api/sessions",{"no_project":True})["id"]
            path=f"/api/sessions/{sid}/message"
            call(path,{"text":"First"})
            before=call(f"/api/sessions/{sid}")["history"]
            self.assertEqual(before[1]["text"],"fixture ✓")
            call(path,{"text":"Rejected tool request"},501)
            self.assertEqual(call(f"/api/sessions/{sid}")["history"],before)
            call(path,{"text":"Third"})
            self.assertEqual(len(call(f"/api/sessions/{sid}")["history"]),6)
            first,second,third=[i[2] for i in fixture.requests]
            self.assertEqual(first["input"][-1]["content"][0]["text"],"First")
            self.assertEqual(third["input"][-1]["content"][0]["text"],"Third")
            self.assertEqual(third["input"][1]["content"][0]["text"],"fixture ✓")
            self.assertNotIn("id",third["input"][1])
            self.assertNotIn("Rejected tool request",json.dumps(third))
            for _,headers,body in fixture.requests:
                self.assertNotIn("Authorization",headers)
                self.assertEqual(body["model"],"offline-fixture")
            meta=json.loads((root/"sessions"/sid/".state/meta.json").read_text())
            self.assertEqual(meta["fixture_usage"]["input_tokens_details"]["cached_tokens"],100)
            self.assertEqual(meta["model_calls"],0)
        finally:
            proc.terminate();proc.communicate(timeout=5);fixture.close()
            # Remove only this test's own generated lab, never an external directory.
            import shutil
            shutil.rmtree(root)

    def test_no_real_model_or_redirect(self):
        res,_,n=self.invoke(lambda h:send(h,sse(ready())),model="not-a-fixture",ok=False)
        self.assertEqual(n,0);self.assertEqual(res["kind"],"Configuration")


if __name__=="__main__":unittest.main(verbosity=2)
