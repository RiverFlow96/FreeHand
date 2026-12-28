"""Independent RFC6455 TLS test peer; never connects to a real provider."""
import base64
import hashlib
import json
import struct
import subprocess
import time
import tempfile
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

    def run_ws(self, f, *, idle=700,total=2500,cancel=0,ok=True,repeat=1,ca=None,body=None,token=tls.SECRET,origin=None,extra=None):
        body=body or {"model":"offline-fixture","input":[{"role":"user","content":"test"}],"stream":True,"background":False,"prompt_cache_key":tls.UUID}
        spec={"base":f.origin+"/gateway/v1","approved_origin":origin or f.origin,"ca_pem":self.ca if ca is None else ca,
              "auth":"bearer","token":token,"body":body,"session_id":tls.UUID,"repeat":repeat}
        spec.update(extra or {})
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
        self.assertEqual([r["response"]["status"] for r in result],["completed","completed"])
        self.assertEqual([r["digest"]["text"] for r in result],["fallback","fallback"])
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

    @staticmethod
    def created(h,rid):
        event(h,{"type":"response.created","response":{"id":rid,"status":"in_progress"}})

    @staticmethod
    def completed(h,rid,items,tokens=10):
        event(h,{"type":"response.completed","response":{"id":rid,"status":"completed","output":items,"usage":{"input_tokens":tokens,"output_tokens":1}}})

    @staticmethod
    def ack(h,rid,accepted=True,aid="steer-1"):
        event(h,{"type":"response.steer.accepted" if accepted else "response.steer.failed",
                 "steer":{"id":aid,"previous_response_id":rid}})

    @staticmethod
    def steer_input(id,text,delay=0):
        return {"id":id,"text":text,"delay_ms":delay}

    def test_early_steer_accepted_continuation_and_usage(self):
        received=[]
        def peer(h):
            handshake(h);read(h);self.created(h,"r1")
            received.append(json.loads(read(h)[1]))
            self.ack(h,"r1")
            self.completed(h,"r1",[msg("first")],11)
            self.created(h,"r2")
            self.completed(h,"r2",[msg("second")],22)
        f=self.fixture(peer)
        out,_=self.run_ws(f,extra={"steers":[self.steer_input("a","change direction")]})
        result=out["results"][0]
        self.assertEqual(received,[{"type":"response.steer","previous_response_id":"r1","input":"change direction"}])
        self.assertEqual(result["response"]["output"],[msg("first"),{"type":"message","role":"user","content":[{"type":"input_text","text":"change direction"}]},msg("second")])
        self.assertEqual(result["response"]["_steered"],["change direction"])
        self.assertEqual(result["previous_usage"],[{"input_tokens":11,"output_tokens":1}])
        self.assertEqual(result["response"]["usage"]["input_tokens"],22)
        self.assertEqual([c[0]["state"] for c in out["checkpoints"]],["queued","sending","accepted","incorporated","incorporated"])
        self.assertEqual(len(f.requests),1)

    def test_live_steer_after_response_created(self):
        received=[]
        def peer(h):
            handshake(h);read(h);self.created(h,"r1")
            received.append(json.loads(read(h)[1]))
            self.ack(h,"r1");self.completed(h,"r1",[])
            self.created(h,"r2");self.completed(h,"r2",[msg("live")])
        f=self.fixture(peer)
        out,_=self.run_ws(f,idle=900,extra={"steers":[self.steer_input("live","while running",120)]})
        self.assertEqual(received[0]["previous_response_id"],"r1")
        self.assertEqual(out["results"][0]["response"]["_steered"],["while running"])

    def test_two_messages_serialized_across_continuations(self):
        received=[]
        def peer(h):
            handshake(h);read(h)
            for n in (1,2):
                rid=f"r{n}";self.created(h,rid);received.append(json.loads(read(h)[1]))
                self.ack(h,rid,aid=f"s{n}");self.completed(h,rid,[msg(rid)])
            self.created(h,"r3");self.completed(h,"r3",[msg("end")])
        f=self.fixture(peer)
        out,_=self.run_ws(f,extra={"steers":[self.steer_input("first","a"),self.steer_input("second","b")]})
        self.assertEqual([x["previous_response_id"] for x in received],["r1","r2"])
        self.assertEqual(out["results"][0]["response"]["_steered"],["a","b"])
        self.assertEqual(len(out["results"][0]["previous_usage"]),2)

    def test_steer_refused_after_completion_stays_deferred(self):
        def peer(h):
            handshake(h);read(h);self.created(h,"r1");read(h)
            self.completed(h,"r1",[msg("original")]);self.ack(h,"r1",False)
        f=self.fixture(peer)
        out,_=self.run_ws(f,extra={"steers":[self.steer_input("a","unaccepted")]})
        r=out["results"][0]
        self.assertEqual(r["steering"][0]["state"],"deferred")
        self.assertEqual(r["response"]["_steered"],[])
        self.assertEqual(r["response"]["output"],[msg("original")])

    def test_tool_terminal_does_not_lose_accepted_or_queued(self):
        call={"type":"function_call","call_id":"call-fake","name":"echo","arguments":"{}"}
        def peer(h):
            handshake(h);read(h);self.created(h,"r1");read(h)
            self.ack(h,"r1");self.completed(h,"r1",[call])
        f=self.fixture(peer)
        out,_=self.run_ws(f,extra={"steers":[self.steer_input("a","accepted"),self.steer_input("b","queued")]})
        r=out["results"][0]
        self.assertEqual(r["response"]["output"],[call])
        self.assertEqual(r["response"]["_steered"],[])
        self.assertEqual([e["state"] for e in r["steering"]],["deferred","deferred"])

    def test_failed_send_checkpoint_never_sends_steer(self):
        frames=[]
        def peer(h):
            handshake(h);read(h);self.created(h,"r1")
            try:frames.append(read(h))
            except (OSError,ValueError,struct.error):pass
        f=self.fixture(peer)
        out,_=self.run_ws(f,ok=False,extra={"steers":[self.steer_input("a","intent fails")],"fail_persist_at":1})
        self.assertEqual(out["kind"],"Storage")
        self.assertEqual(out["checkpoints"][-1][0]["state"],"queued")
        self.assertEqual(frames,[])
        self.assertEqual(len(f.requests),1)

    def test_disconnect_after_steer_keeps_ambiguous_intent_no_fallback(self):
        received=[]
        def peer(h):
            handshake(h);read(h);self.created(h,"r1");received.append(read(h))
            frame(h,struct.pack("!H",1001),op=8)
        f=self.fixture(peer)
        out,_=self.run_ws(f,ok=False,extra={"steers":[self.steer_input("a","possibly delivered")]})
        self.assertEqual(out["kind"],"StreamInterrupted")
        self.assertEqual(out["checkpoints"][-1][0]["state"],"sending")
        self.assertEqual(len(received),1);self.assertEqual(len(f.requests),1)
        # Restored ambiguous intent cannot launch another response.create.
        f2=self.fixture(lambda h:handshake(h))
        again,_=self.run_ws(f2,ok=False,extra={"steers":[],"restore":out["checkpoints"][-1]})
        self.assertEqual(again["kind"],"Ambiguous");self.assertEqual(f2.requests,[])

    def test_wrong_response_ack_fails_without_deleting_intent(self):
        def peer(h):
            handshake(h);read(h);self.created(h,"r1");read(h);self.ack(h,"wrong")
        f=self.fixture(peer)
        out,_=self.run_ws(f,ok=False,extra={"steers":[self.steer_input("a","test")]})
        self.assertEqual(out["kind"],"Protocol")
        self.assertEqual(out["checkpoints"][-1][0]["state"],"sending")
        self.assertEqual(len(f.requests),1)

    def test_fallback_retains_all_inbox_messages(self):
        def peer(h):
            if h.command=="GET":tls.send(h,b"{}",status=403,ctype="application/json")
            else:tls.send(h,sse(ready([msg("fallback")])))
        f=self.fixture(peer)
        out,_=self.run_ws(f,extra={"steers":[self.steer_input("a","queued fallback")]})
        self.assertEqual(out["results"][0]["transport"],"http")
        self.assertEqual(out["results"][0]["steering"][0]["state"],"deferred")
        self.assertEqual(len(f.requests),2)

    def test_duplicate_input_id_refused_before_network(self):
        f=self.fixture(lambda h:handshake(h))
        out,_=self.run_ws(f,ok=False,extra={"steers":[self.steer_input("a","one"),self.steer_input("a","two")]})
        self.assertEqual(out["kind"],"Protocol")
        self.assertEqual(f.requests,[])

    def test_real_session_journal_is_written_before_network_and_blocks_restart(self):
        with tempfile.TemporaryDirectory(prefix="steering-journal-") as temp:
            root=Path(temp)/"lab"
            observed=[]
            def peer(h):
                handshake(h);read(h);self.created(h,"r1");read(h)
                # Independent peer checks the actual persisted journal after receiving steer.
                files=list(root.glob("sessions/*/.state/native-steering.json"))
                assert len(files)==1
                observed.append(json.loads(files[0].read_text()))
                frame(h,struct.pack("!H",1001),op=8)
            f=self.fixture(peer)
            result,_=self.run_ws(f,ok=False,extra={"steers":[self.steer_input("a","durable intent")],"journal_root":str(root)})
            self.assertEqual(result["kind"],"StreamInterrupted")
            self.assertEqual(observed[0][0]["state"],"sending")
            path=root/"sessions"/result["journal_session"]/".state"/"native-steering.json"
            self.assertEqual(json.loads(path.read_text()),observed[0])
            self.assertEqual(path.stat().st_mode & 0o777,0o600)
            f2=self.fixture(lambda h:handshake(h))
            blocked,_=self.run_ws(f2,ok=False,extra={"steers":[],"journal_root":str(root),"journal_session":result["journal_session"]})
            self.assertEqual(blocked["kind"],"Ambiguous")
            self.assertEqual(f2.requests,[])
            self.assertEqual(json.loads(path.read_text()),observed[0])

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
