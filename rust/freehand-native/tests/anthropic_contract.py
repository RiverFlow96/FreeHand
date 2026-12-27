"""Compare a native Messages fixture against the installed official SDK and original adapter."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from freehand.runtime import providers
from provider_contract import Fixture, send, sse
from contract import BIN


def frame(kind,**kw):
    return {"type":kind,**kw}


def stream(stop="tool_use",details=None):
    messages=[frame("message_start",message={"id":"synthetic","type":"message","role":"assistant","model":"offline-fixture",
               "content":[],"stop_reason":None,"stop_sequence":None,
               "usage":{"input_tokens":10,"cache_creation_input_tokens":5,"cache_read_input_tokens":30,"output_tokens":1}}),
              frame("ping"),
              frame("content_block_start",index=0,content_block={"type":"thinking","thinking":"","signature":""}),
              frame("content_block_delta",index=0,delta={"type":"thinking_delta","thinking":"Comprobar 🔥"}),
              frame("content_block_delta",index=0,delta={"type":"signature_delta","signature":"replaced"}),
              frame("content_block_delta",index=0,delta={"type":"signature_delta","signature":"synthetic"}),
              frame("content_block_stop",index=0),
              frame("content_block_start",index=1,content_block={"type":"text","text":""}),
              frame("content_block_delta",index=1,delta={"type":"text_delta","text":"Hola 🧊"}),
              frame("content_block_stop",index=1),
              frame("content_block_start",index=2,content_block={"type":"tool_use","id":"synthetic-tool","name":"read","input":{}}),
              frame("content_block_delta",index=2,delta={"type":"input_json_delta","partial_json":'{"z": "a'}),
              frame("content_block_delta",index=2,delta={"type":"input_json_delta","partial_json":'bc", "a": 2}'}),
              frame("content_block_stop",index=2),
              frame("message_delta",delta={"stop_reason":stop,"stop_sequence":None,**({"stop_details":details} if details else {})},usage={"output_tokens":12,"input_tokens":None,"cache_read_input_tokens":34}),
              frame("message_stop")]
    return messages


def encode(frames):
    return b"".join(b"event: "+f["type"].encode()+b"\n"+sse(f) for f in frames)


def sdk_compare(fixture_port,raw):
    events=[]
    agent=SimpleNamespace(_on_stream=lambda k,d:events.append([k,d]),_check_cancel=lambda:None)
    with providers.anthropic_client("fake-only",f"http://127.0.0.1:{fixture_port}",timeout=5) as client:
        with client.beta.messages.stream(model="offline-fixture",messages=[{"role":"user","content":"test"}],max_tokens=20) as st:
            kinds={}
            for e in st:
                providers.Anthropic.relay(agent,e,kinds)
            message=st.get_final_message().to_dict()
    return message,events


class AnthropicContract(unittest.TestCase):
    def run_fixture(self, raw, *, plain=False, good=True, compare=False):
        fixture=Fixture(lambda h:send(h,raw,ctype="application/json" if plain else "text/event-stream",delays=True))
        try:
            with tempfile.TemporaryDirectory() as home:
                env={**os.environ,"HOME":home,"USERPROFILE":home,"FREEHAND_HOME":home,"PATH":"",
                     "ANTHROPIC_API_KEY":"NEVER-SEND","HTTP_PROXY":"http://127.0.0.1:1","ALL_PROXY":"http://127.0.0.1:1","NO_PROXY":""}
                body={"model":"offline-fixture","messages":[{"role":"user","content":"test"}],"max_tokens":20,"stream":not plain}
                p=subprocess.run([BIN,"provider-anthropic-fixture",str(fixture.port),"1000","5000","0"],
                    input=json.dumps(body),text=True,capture_output=True,timeout=7,env=env,cwd=home)
                self.assertEqual(p.returncode==0,good,p.stderr)
                self.assertEqual(list(Path(home).iterdir()),[])
                self.assertEqual(len(fixture.requests),1)
                path,headers,received=fixture.requests[0]
                self.assertEqual(path,"/v1/messages")
                self.assertEqual(body,received)
                self.assertNotIn("x-api-key",{k.lower():v for k,v in headers.items()})
                self.assertNotIn("Authorization",headers)
                out=json.loads(p.stdout)
                if compare:
                    msg,events=(json.loads(raw),[]) if plain else sdk_compare(fixture.port,raw)
                    r=out["response"]
                    self.assertEqual(r["output"],msg["content"])
                    self.assertEqual(r["usage"],providers.Anthropic.usage(msg))
                    self.assertEqual(r["model"],msg["model"])
                    self.assertEqual(r["stop_reason"],msg["stop_reason"])
                    self.assertEqual(r["input_transformations"],msg.get("input_transformations"))
                    expected_status="incomplete" if msg["stop_reason"] in ("max_tokens","model_context_window_exceeded") else "completed"
                    self.assertEqual(r["status"],expected_status)
                    self.assertEqual(out["events"],events)
                    restored=providers.Anthropic().digest(r)
                    expected=dict(zip(("kept","calls","text"),restored))
                    for calls in (out["digest"]["calls"],expected["calls"]):
                        for c in calls:c["arguments"]=json.loads(c["arguments"])
                    self.assertEqual(out["digest"],expected)
                return out
        finally:
            fixture.close()

    def test_sdk_block_assembly_and_usage(self):
        self.run_fixture(encode(stream()),compare=True)

    def test_max_tokens_and_refusal_are_not_completed_tools(self):
        for reason in ("max_tokens","refusal","model_context_window_exceeded"):
            result=self.run_fixture(encode(stream(reason)),compare=True)
            self.assertEqual(result["response"]["incomplete_details"]["reason"],reason)
            self.assertEqual(result["response"]["refusal"],{"type":"refusal"} if reason=="refusal" else None)
            if reason in ("max_tokens","refusal"):
                self.assertIn("not run",result["digest"]["calls"][0]["invalid"])

    def test_plain_json(self):
        obj={"model":"offline-fixture","content":[{"type":"text","text":"plain"}],"stop_reason":"end_turn","usage":{"input_tokens":30,"output_tokens":2}}
        self.run_fixture(json.dumps(obj).encode(),plain=True,compare=True)

    def test_interrupted_or_malformed(self):
        for frames,kind in [(stream()[:-1],"StreamInterrupted"),(stream()[:-2],"StreamInterrupted"),
            ([frame("content_block_delta",index=3,delta={"type":"text_delta","text":"error"})],"Protocol"),
            ([frame("error",error={"type":"overloaded_error","message":"busy"})],"StreamFailure")]:
            out=self.run_fixture(encode(frames),good=False)
            self.assertEqual(out["kind"],kind)


if __name__=="__main__":unittest.main()
