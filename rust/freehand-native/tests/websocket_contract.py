"""Independent RFC6455 TLS test peer; never connects to a real provider."""
import base64
import hashlib
import json
import struct
import subprocess
import time
import unittest
from pathlib import Path

import tls_contract as tls
from provider_contract import ready, msg, sse
from contract import BIN
from freehand.runtime import providers

GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def handshake(h, *, bad=False):
    h.send_response(101)
    h.send_header("Connection", "Upgrade")
    h.send_header("Upgrade", "websocket")
    accept = base64.b64encode(hashlib.sha1((h.headers["sec-websocket-key"] + GUID).encode()).digest()).decode()
    h.send_header("Sec-WebSocket-Accept", "invalid" if bad else accept)
    h.end_headers()
    h.wfile.flush()


def read(h):
    a, b = h.rfile.read(2)
    assert b & 128, "client frames must be masked"
    n = b & 127
    if n == 126:
        n = struct.unpack("!H", h.rfile.read(2))[0]
    elif n == 127:
        n = struct.unpack("!Q", h.rfile.read(8))[0]
    assert n <= 16_000_000
    key = h.rfile.read(4)
    raw = h.rfile.read(n)
    return a & 15, bytes(c ^ key[i % 4] for i,c in enumerate(raw))


def frame(h, payload, op=1, final=True):
    n = len(payload)
    head = bytes([(128 if final else 0) | op])
    head += bytes([n]) if n < 126 else b"\x7e" + struct.pack("!H", n) if n < 65536 else b"\x7f" + struct.pack("!Q",n)
    h.wfile.write(head + payload)
    h.wfile.flush()


def event(h, data):
    frame(h, json.dumps(data).encode())


class WebSocketContract(unittest.TestCase):
    setUpClass = classmethod(tls.TLSContract.setUpClass.__func__)
    tearDownClass = classmethod(tls.TLSContract.tearDownClass.__func__)
    setUp = tls.TLSContract.setUp
    tearDown = tls.TLSContract.tearDown
    fixture = tls.TLSContract.fixture

    def run_ws(self, f, *, idle=700,total=2500,cancel=0,ok=True,repeat=1,ca=None,body=None,token=tls.SECRET,origin=None):
        body=body or {"model":"offline-fixture","input":[{"role":"user","content":"test"}],"stream":True,"background":False,"prompt_cache_key":tls.UUID}
        spec={"base":f.origin+"/gateway/v1","approved_origin":origin or f.origin,"ca_pem":self.ca if ca is None else ca,
              "auth":"bearer","token":token,"body":body,"session_id":tls.UUID,"repeat":repeat}
        env={"PATH":"","HOME":self.home.name,"LANG":"C.UTF-8","HTTPS_PROXY":"http://127.0.0.1:1","NO_PROXY":"",
             "SSLKEYLOGFILE":str(Path(self.home.name)/"forbidden.keys"),"OPENAI_API_KEY":"ENV-NEVER-SEND"}
        p=subprocess.run([BIN,"provider-ws-fixture",str(idle),str(total),str(cancel)],input=json.dumps(spec),
                         capture_output=True,text=True,timeout=6,cwd=self.home.name,env=env)
        self.assertEqual(p.returncode==0,ok,p.stdout+p.stderr)
        self.assertNotIn(token,p.stdout+p.stderr)
        self.assertNotIn("ENV-NEVER-SEND",p.stdout+p.stderr)
        self.assertEqual(list(Path(self.home.name).iterdir()),[])
        return json.loads(p.stdout),body

    def test_fragmented_events_ping_affinity_and_wire_equivalence(self):
        creates=[]
        items=[{"type":"response.created","response":{"id":"offline"}},
               {"type":"response.output_item.done","output_index":0,"item":msg("hola 🦀")},
               ready()]
        def peer(h):
            handshake(h)
            op,raw=read(h);assert op==1
            creates.append(json.loads(raw))
            text=json.dumps(items[0]).encode()
            frame(h,text[:8],final=False)
            frame(h,b"ping",op=9)
            frame(h,text[8:],op=0)
            self.assertEqual(read(h),(10,b"ping"))
            for e in items[1:]:event(h,e)
        f=self.fixture(peer)
        out,body=self.run_ws(f)
        self.assertEqual(out[0]["transport"],"websocket")
        self.assertEqual(out[0]["response"],providers.read_stream(__import__("io").BytesIO(b"".join(map(sse,items)))))
        self.assertEqual(len(f.requests),1)
        self.assertEqual(f.requests[0][1]["authorization"],"Bearer "+tls.SECRET)
        self.assertEqual(f.requests[0][1]["session_id"],"aabbccdd-eeff-0011-2233-445566778899")
        self.assertEqual(creates,[{**{k:v for k,v in body.items() if k not in ("stream","background")},"type":"response.create"}])

    def test_refusal_falls_back_once_and_is_sticky(self):
        def peer(h):
            if h.command=="GET":tls.send(h,b"{}",status=403,ctype="application/json")
            else:tls.send(h,sse(ready([msg("fallback")])))
        f=self.fixture(peer)
        result,body=self.run_ws(f,repeat=2)
        self.assertEqual([r["transport"] for r in result],["http","http"])
        self.assertIn("Falling back from WebSockets to HTTPS transport.",result[0]["fallback"])
        self.assertIsNone(result[1]["fallback"])
        self.assertEqual([r[2] for r in f.requests],[None,body,body])
        self.assertEqual(f.requests[0][1]["session_id"],f.requests[1][1]["session_id"])

    def test_bad_accept_never_sends_create_and_uses_https(self):
        def peer(h):
            if h.command=="GET":handshake(h,bad=True)
            else:tls.send(h,sse(ready([msg("fallback")])))
        f=self.fixture(peer)
        out,_=self.run_ws(f)
        self.assertEqual(out[0]["transport"],"http")
        self.assertEqual(len(f.requests),2)

    def test_handshake_timeout_uses_remaining_total_budget(self):
        def peer(h):
            if h.command=="GET":time.sleep(.5)
            else:tls.send(h,sse(ready([msg("fallback")])))
        f=self.fixture(peer)
        out,_=self.run_ws(f,idle=150,total=1500)
        self.assertEqual(out[0]["transport"],"http")
        self.assertIn("timed out",out[0]["fallback"])
        self.assertEqual(len(f.requests),2)

    def test_http_status_retry_after_and_redirect_not_replayed(self):
        for status in (301,401,429,503):
            with self.subTest(status=status):
                f=self.fixture(lambda h:tls.send(h,b'{"error":{"code":"subscription_sharing_usage_limit_exceeded"}}',status=status,ctype="application/json",headers={"Retry-After":"3","Location":"https://invalid.test/"}))
                out,_=self.run_ws(f,ok=False)
                self.assertEqual(out["kind"],"HTTPStatusError")
                self.assertEqual(out["status"],status)
                self.assertEqual(out["retry_after"],3)
                self.assertEqual(out["code"],"subscription_sharing_usage_limit_exceeded")
                self.assertEqual(len(f.requests),1)

    def test_drop_after_create_never_posts_even_before_first_event(self):
        creates=[]
        def peer(h):
            handshake(h);creates.append(json.loads(read(h)[1]))
            frame(h,struct.pack("!H",1001),op=8)
        f=self.fixture(peer)
        out,_=self.run_ws(f,ok=False)
        self.assertEqual(out["kind"],"StreamInterrupted")
        self.assertEqual(len(creates),1)
        self.assertEqual(len(f.requests),1)

    def test_partial_tool_response_does_not_return_or_repeat(self):
        def peer(h):
            handshake(h);read(h)
            event(h,{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","call_id":"test","name":"fake","arguments":"{}"}})
            frame(h,struct.pack("!H",1001),op=8)
        f=self.fixture(peer)
        result,_=self.run_ws(f,ok=False)
        self.assertEqual(result["kind"],"StreamInterrupted")
        self.assertEqual(len(f.requests),1)
        self.assertNotIn("function_call",json.dumps(result))

    def test_pings_cannot_extend_idle_deadline(self):
        def peer(h):
            handshake(h);read(h)
            for _ in range(30):
                frame(h,b"ping",op=9)
                time.sleep(.035)
        f=self.fixture(peer)
        start=time.monotonic()
        out,_=self.run_ws(f,idle=180,total=2000,ok=False)
        self.assertEqual(out["kind"],"StreamInterrupted")
        self.assertLess(time.monotonic()-start,1.5)
        self.assertEqual(len(f.requests),1)

    def test_cancel_during_handshake_does_not_fallback(self):
        f=self.fixture(lambda h:time.sleep(.5))
        result,_=self.run_ws(f,ok=False,cancel=100)
        self.assertEqual(result["kind"],"Cancelled")
        self.assertLessEqual(len(f.requests),1)

    def test_cancel_after_create_never_replays(self):
        creates=[]
        def peer(h):
            handshake(h);creates.append(read(h));time.sleep(.5)
        f=self.fixture(peer)
        out,_=self.run_ws(f,cancel=200,ok=False)
        self.assertEqual(out["kind"],"Cancelled")
        self.assertEqual(len(creates),1)
        self.assertEqual(len(f.requests),1)

    def test_invalid_json_and_secret_echo_never_escape(self):
        for secret in (False,True):
            with self.subTest(secret=secret):
                def peer(h):
                    handshake(h);read(h)
                    if secret:event(h,ready([msg(tls.SECRET)]))
                    else:frame(h,b"not-json")
                f=self.fixture(peer)
                out,_=self.run_ws(f,ok=False)
                self.assertEqual(out["kind"],"Protocol")
                self.assertEqual(len(f.requests),1)

    def test_oversized_frame_rejected_before_allocating_payload(self):
        def peer(h):
            handshake(h);read(h)
            h.wfile.write(b"\x81\x7f"+struct.pack("!Q",16_000_000))
            h.wfile.flush()
        f=self.fixture(peer)
        out,_=self.run_ws(f,ok=False)
        self.assertEqual(out["kind"],"StreamInterrupted")
        self.assertEqual(len(f.requests),1)

    def test_total_deadline_despite_continuous_events(self):
        def peer(h):
            handshake(h);read(h)
            for _ in range(50):
                event(h,{"type":"response.output_text.delta","delta":"."})
                time.sleep(.045)
        f=self.fixture(peer)
        out,_=self.run_ws(f,idle=200,total=400,ok=False)
        self.assertIn(out["kind"],("Timeout","StreamInterrupted"))
        self.assertEqual(len(f.requests),1)

    def test_tls_wrong_ca_and_unapproved_origin_never_reach_peer(self):
        f=self.fixture(lambda h:handshake(h))
        out,_=self.run_ws(f,ok=False,ca=self.other_ca)
        self.assertIn(out["kind"], ("Transport","Timeout"))
        self.assertEqual(f.requests,[])
        out,_=self.run_ws(f,ok=False,origin="https://127.0.0.1:1")
        self.assertEqual(out["kind"],"Configuration")
        self.assertEqual(f.requests,[])


if __name__=="__main__":
    unittest.main()
