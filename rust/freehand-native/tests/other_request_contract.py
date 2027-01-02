"""Compare the native executable's request constructors with the Python host."""
import json
import os
from pathlib import Path
import random
import subprocess
import sys
from types import SimpleNamespace
import unittest

ROOT=Path(__file__).resolve().parents[3]
sys.path.insert(0,str(ROOT/"src"))
from freehand.runtime import providers  # noqa: E402

BIN=Path(os.environ.get("FREEHAND_NATIVE_BIN", ROOT/"rust/freehand-native/target/debug/freehand-native")).resolve()


def call(protocol,spec):
    p=subprocess.run([str(BIN),"build-"+protocol+"-request"],input=json.dumps(spec,ensure_ascii=True),text=True,capture_output=True,
                     env={"PATH":"","LANG":"C.UTF-8"},timeout=5,check=True)
    return json.loads(p.stdout)


class OtherRequest(unittest.TestCase):
    def test_production_matrix(self):
        r=random.Random(42628)
        tools=[{"type":"function","name":"echo","description":"fixture","parameters":{"type":"object"}}]
        models=[("api.deepseek.com","deepseek-v4-pro"),("api.moonshot.ai","kimi-k2.7"),("api.mistral.ai","mistral-large-4"),
                ("openrouter.ai","anthropic/claude-opus-5"),("api.minimax.io","minimax-m4"),("api.z.ai","glm-5.3"),
                ("dashscope.aliyuncs.com","qwen4"),("generativelanguage.googleapis.com","gemini-4"),("api.openai.com","gpt-6.3-astra")]
        for _ in range(180):
            host,model=r.choice(models)
            items=[{"role":"user","content":[{"type":"input_text","text":"hola 🦀"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"fixture"}}]},
                   {"role":"assistant","content":None,"reasoning_content":"fixture","tool_calls":[{"id":"call-123456789","function":{"name":"echo","arguments":"{}"}},{"id":"call_123456789","function":{"name":"echo","arguments":"{}"}}]},
                   {"role":"tool","tool_call_id":"call-123456789","content":"one"},
                   {"role":"tool","tool_call_id":"call_123456789","content":"two"},{"role":"user","content":"continue"}]
            cfg={"model":model,"api_base":"https://"+host,"stream":r.choice([True,False]),"reasoning_effort":r.choice(["none","low","high","max",None]),
                 "send_reasoning":r.choice(["auto","off","on"]),"max_output_tokens":r.choice([None,4096,"0"]),"request_extra":r.choice([{},{"temperature":0.3}])}
            no_stream=r.choice([True,False])
            a=SimpleNamespace(cfg=cfg,items=items,prompt="example",tools=tools,_no_stream_options=no_stream)
            orig=providers.imagefiles.outgoing
            try:
                providers.imagefiles.outgoing=lambda ag,_:ag.items
                expected=providers.Chat().body(a)
            finally:providers.imagefiles.outgoing=orig
            spec={"model":model,"host":host,"prompt":a.prompt,"items":items,"tools":tools,"stream":cfg["stream"],"no_stream_options":no_stream,
                  "effort":cfg["reasoning_effort"],"send_reasoning":cfg["send_reasoning"],"max_output_tokens":int(cfg["max_output_tokens"]) if cfg["max_output_tokens"] else None,
                  "extra":cfg["request_extra"]}
            self.assertEqual(call("chat",spec),expected)
        for _ in range(120):
            model=r.choice(["claude-3-5-sonnet","claude-opus-4-8","claude-fable-5-2","claude-sonnet-6-5","gw-claude-sonnet-5-5"])
            items=[{"role":"assistant","content":[{"type":"thinking","thinking":"incomplete"},{"type":"thinking","thinking":"kept","signature":"synthetic"},
                                                  {"type":"tool_use","id":"a","name":"echo","input":{}}]},
                   {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"one"}]},
                   {"role":"user","content":[{"type":"tool_result","tool_use_id":"b","content":"two"}]},
                   {"role":"system","content":"note"},{"role":"assistant","content":[{"type":"text","text":"answer"}]}]
            cfg={"model":model,"accounts":{"gw-":"demo"},"reasoning_effort":r.choice(["none","off","high",None]),
                 "reasoning_summary":r.choice([True,False]),"parallel_tool_calls":r.choice([True,False]),"max_output_tokens":r.choice([None,2048,"0"])}
            a=SimpleNamespace(cfg=cfg,items=items,prompt="system",tools=tools)
            orig=providers.imagefiles.outgoing
            try:
                providers.imagefiles.outgoing=lambda ag,_:ag.items
                expected=providers.Anthropic().params(a)
            finally:providers.imagefiles.outgoing=orig
            spec={"model":model,"account_routes":[["gw-","demo"]],"items":items,"prompt":"system","tools":tools,"effort":cfg["reasoning_effort"],
                  "summary":cfg["reasoning_summary"],"parallel_tool_calls":cfg["parallel_tool_calls"],
                  "max_output_tokens":int(cfg["max_output_tokens"]) if cfg["max_output_tokens"] else None}
            self.assertEqual(call("anthropic",spec),expected)

    def test_native_anthropic_wire_cache_breakpoints(self):
        items=[{"role":"user","content":[{"type":"text","text":"one"}]},
               {"role":"assistant","content":[{"type":"thinking","signature":"fixture","thinking":"reason"}]},
               {"role":"user","content":[{"type":"text","text":"three"}]},
               {"role":"assistant","content":[{"type":"text","text":"four"}]},
               {"role":"user","content":[{"type":"text","text":"five"}]}]
        spec={"model":"claude-opus-5","items":items,"prompt":"system","request_ends":[2,3,5]}
        a=SimpleNamespace(cfg={"model":"claude-opus-5"},items=items,prompt="system",tools=[])
        orig=providers.imagefiles.outgoing
        try:
            providers.imagefiles.outgoing=lambda ag,_:ag.items
            expected=providers.Anthropic().params(a)
            points=providers.Anthropic.cache_points(spec["request_ends"],expected["messages"])
            expected["messages"]=providers.mark_cache_points(expected["messages"],points)
        finally:providers.imagefiles.outgoing=orig
        got=call("anthropic",spec)
        self.assertEqual(got,expected)
        self.assertEqual(points,[0,2,3])
        self.assertNotIn("cache_control",items[0]["content"][0])

    def test_invalid_shape_fails_without_output(self):
        for cmd in ["build-chat-request","build-anthropic-request"]:
            p=subprocess.run([str(BIN),cmd],input='{"items":[3]}',text=True,capture_output=True,env={"PATH":""},timeout=5)
            self.assertNotEqual(p.returncode,0)
            self.assertEqual(p.stdout,"")


if __name__=="__main__":
    if os.environ.get("RUST_ANYTHING_MODE")!="old":sys.exit("Set RUST_ANYTHING_MODE=old")
    unittest.main()
