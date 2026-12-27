"""Independent Chat Completions loopback differential tests; no real inference."""
import io
import json
import os
import subprocess
import tempfile
import unittest
from types import SimpleNamespace
from pathlib import Path
from freehand.runtime import providers
from provider_contract import Fixture, send, sse
from contract import BIN


def chunk(delta, finish=None, **extra):
    return {"choices":[{"delta":delta,"finish_reason":finish}],**extra}


class ChatContract(unittest.TestCase):
    def invoke(self, raw, *, stream=True, ctype="text/event-stream", status=200, headers=None, good=True):
        mock=Fixture(lambda h: send(h,raw,status=status,ctype=ctype,headers=headers,delays=True))
        try:
            with tempfile.TemporaryDirectory(prefix="native-chat-") as home:
                env={**os.environ,"HOME":home,"USERPROFILE":home,"FREEHAND_HOME":home,"PATH":"",
                     "OPENAI_API_KEY":"NEVER-SEND","HTTP_PROXY":"http://127.0.0.1:1","ALL_PROXY":"http://127.0.0.1:1","NO_PROXY":""}
                body={"model":"offline-fixture","messages":[{"role":"user","content":"test"}],"stream":stream}
                p=subprocess.run([BIN,"provider-chat-fixture",str(mock.port),"1000","5000","0"],
                    input=json.dumps(body),text=True,capture_output=True,timeout=7,env=env,cwd=home)
                self.assertEqual(p.returncode==0,good,p.stderr)
                self.assertEqual(list(Path(home).iterdir()),[])
                self.assertEqual(len(mock.requests),1)
                path,recv_headers,recv_body=mock.requests[0]
                self.assertEqual(path,"/v1/chat/completions")
                self.assertEqual(recv_body,body)
                self.assertNotIn("Authorization",recv_headers)
                self.assertNotIn("Proxy-Authorization",recv_headers)
                return json.loads(p.stdout)
        finally:
            mock.close()

    def compare(self, raw, *, plain=False):
        events=[]
        chat=providers.Chat()
        expected=chat.from_json(json.loads(raw)) if plain else chat.read_stream(io.BytesIO(raw),SimpleNamespace(_on_stream=lambda k,d:events.append([k,d])))
        native=self.invoke(raw,ctype="application/json" if plain else "text/event-stream")
        self.assertEqual(native["response"],expected)
        self.assertEqual(native["events"],events)
        self.assertEqual(native["digest"],dict(zip(("kept","calls","text"),chat.digest(expected))))

    def test_fragmented_tools_vendor_signatures_and_reasoning(self):
        frames=[
            chunk({"reasoning":"A 🦊","reasoning_details":[{"index":0,"type":"reasoning.text","text":"A","signature":"s"}]},model="offline-fixture"),
            chunk({"reasoning_content":" B","reasoning_details":[{"index":0,"type":"reasoning.text","text":"B","signature":"ig"},{"index":1,"type":"reasoning.encrypted","data":"c1"}]}),
            chunk({"reasoning_details":[{"index":1,"type":"reasoning.encrypted","data":"c2"}],"content":"Hola"}),
            chunk({"tool_calls":[{"index":2,"id":"a","function":{"name":"read","arguments":"{"},"extra_content":{"google":{"thought_signature":"test"}}},
                                 {"index":0,"function":{"name":"get","arguments":"["}}]}),
            chunk({"tool_calls":[{"index":2,"function":{"name":"_file","arguments":"}"},"extra_content":{"other":42}},
                                 {"index":0,"function":{"arguments":"]"}}]}),
            chunk({"content":" 🌄"},finish="tool_calls"),
            {"choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":23,"prompt_tokens_details":{"cached_tokens":800,"cache_write_tokens":25},
                                     "completion_tokens_details":{"reasoning_tokens":13},"cost":0.002}},
        ]
        self.compare(b": ping\r\n\r\ndata: junk\n\n"+b"".join(sse(f) for f in frames)+b"data: [DONE]\n\n")

    def test_terminal_finish_and_eof_without_done(self):
        for finish in ("stop","length","content_filter","tool_calls"):
            self.compare(sse(chunk({"content":"fin","refusal":"refused" if finish=="content_filter" else None},finish=finish)).rstrip(b"\n"))
        self.compare(b"data: [DONE]\n\n")

    def test_plain_json_usage_and_refusal(self):
        for finish in ("stop","length","content_filter"):
            d={"model":"offline-fixture","choices":[{"finish_reason":finish,"message":{
                "content":[{"type":"text","text":"one"},{"type":"output_text","text":"two"},{"type":"input_text","text":"ignored"}],
                "reasoning":"hidden","refusal":finish=="content_filter","tool_calls":[{"id":"a","function":{"name":"tool"}}]}}],
                "usage":{"prompt_tokens":"20","completion_tokens":5,"prompt_cache_hit_tokens":12,"cost":0}}
            self.compare(json.dumps(d).encode(),plain=True)

    def test_unfinished_and_http_errors(self):
        for raw,ctype,kind in [(sse(chunk({"content":"partial"})),"text/event-stream","StreamInterrupted"),
            (sse({"error":{"type":"overload","retry_after_ms":100}}),"text/event-stream","StreamFailure"),
            (b'{"choices":[{"message":{"content":"partial"}}]}',"application/json","StreamInterrupted")]:
            result=self.invoke(raw,ctype=ctype,good=False)
            self.assertEqual(result["kind"],kind)
            if kind=="StreamFailure":self.assertEqual((result["code"],result["retry_after"]),("overload",0.1))
        result=self.invoke(b'{"error":"rate"}',ctype="application/json",status=429,headers={"Retry-After":"3"},good=False)
        self.assertEqual((result["kind"],result["status"],result["retry_after"]),("HTTPStatusError",429,3.0))


if __name__=="__main__": unittest.main()
