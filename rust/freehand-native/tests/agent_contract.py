"""Read-only synthetic tool loop and recovery parity; no real tools or provider calls."""
import copy
import json
import os
import random
import subprocess
import tempfile
import unittest
from pathlib import Path
from freehand.runtime import providers
from provider_contract import Fixture,send,sse
from contract import BIN

PROVIDERS={"responses":providers.Responses,"chat":providers.Chat,"anthropic":providers.Anthropic}
PATHS={"responses":"/v1/responses","chat":"/v1/chat/completions","anthropic":"/v1/messages"}

def wire(p,calls=(),text="",status="completed",refuse=False):
    if p=="responses":
        output=[{"type":"function_call","call_id":i,"name":n,"arguments":a} for i,n,a in calls]
        if text or refuse:output.append({"type":"message","role":"assistant","content":[{"type":"refusal","refusal":"no"}] if refuse else [{"type":"output_text","text":text}]})
        return {"status":status,"model":"offline-fixture","output":output,"usage":{"input_tokens":20,"output_tokens":2}}
    if p=="chat":
        msg={"content":text,"tool_calls":[{"id":i,"type":"function","function":{"name":n,"arguments":a}} for i,n,a in calls]}
        return {"choices":[{"message":msg,"finish_reason":"content_filter" if refuse else "length" if status=="incomplete" else "tool_calls" if calls else "stop"}],"model":"offline-fixture","usage":{"prompt_tokens":20,"completion_tokens":2}}
    blocks=[{"type":"tool_use","id":i,"name":n,"input":json.loads(a)} for i,n,a in calls]
    if text:blocks.append({"type":"text","text":text})
    return {"model":"offline-fixture","content":blocks,"stop_reason":"refusal" if refuse else "max_tokens" if status=="incomplete" else "tool_use" if calls else "end_turn","usage":{"input_tokens":20,"output_tokens":2}}

def assistant(p,calls):
    if p=="responses":return [{"type":"function_call","call_id":c,"name":"fixture_echo","arguments":"{}"} for c in calls]
    if p=="chat":return [{"role":"assistant","content":"","tool_calls":[{"id":c,"function":{"name":"fixture_echo","arguments":"{}"}} for c in calls]}]
    return [{"role":"assistant","content":[{"type":"tool_use","id":c,"name":"fixture_echo","input":{}} for c in calls]}]

class AgentContract(unittest.TestCase):
    def invoke(self,p,script,*,items=None,rounds=8,cancel=0):
        pending=iter(script)
        def handler(h):
            response=next(pending,None)
            if response is None:send(h,b'{"error":"unexpected request"}',status=500,ctype="application/json")
            elif isinstance(response,bytes):send(h,response)
            elif callable(response):response(h)
            else:send(h,json.dumps(response).encode(),ctype="application/json")
        f=Fixture(handler)
        try:
            with tempfile.TemporaryDirectory(prefix="agent-fixture-") as home:
                env={**os.environ,"HOME":home,"USERPROFILE":home,"FREEHAND_HOME":home,"PATH":"",
                    "OPENAI_API_KEY":"NEVER-SEND","ANTHROPIC_API_KEY":"NEVER-SEND","HTTP_PROXY":"http://127.0.0.1:1","NO_PROXY":""}
                proc=subprocess.run([BIN,"agent-fixture",p,str(f.port),str(rounds),str(cancel)],input=json.dumps({"text":"start","items":items or []}),text=True,capture_output=True,env=env,cwd=home,timeout=15)
                self.assertEqual(proc.returncode,0,proc.stderr)
                self.assertEqual(list(Path(home).iterdir()),[])
                out=json.loads(proc.stdout)
                self.assertEqual((out["model_calls"],out["bash_calls"]),(0,0))
                for path,h,b in f.requests:
                    self.assertEqual(path,PATHS[p]);self.assertEqual(b["model"],"offline-fixture")
                    self.assertNotIn("authorization",{k.lower():v for k,v in h.items()})
                    self.assertNotIn("x-api-key",{k.lower():v for k,v in h.items()})
                    self.assertEqual(len(b["tools"]),2)
                return out,[b for _,_,b in f.requests]
        finally:f.close()

    def test_pair_repair_differential_all_providers(self):
        rng=random.Random(12627)
        for p,ctor in PROVIDERS.items():
            ref=ctor()
            for _ in range(35):
                items=[]
                for i in range(rng.randrange(1,8)):
                    ids=[f"c{rng.randrange(5)}" for _ in range(rng.randrange(1,4))]
                    items.extend(assistant(p,ids))
                    for id in ids:
                        if rng.choice([True,False]):items.append(ref.tool_result(id,"already done"))
                    items.append({"role":"user","content":"next"})
                old=copy.deepcopy(items)
                added=ref.pair_calls(old,"missing")
                r=subprocess.run([BIN,"repair-fixture",p],input=json.dumps({"items":items,"text":"missing"}),text=True,capture_output=True,timeout=3)
                self.assertEqual(r.returncode,0,r.stderr)
                self.assertEqual(json.loads(r.stdout),{"items":old,"repaired":added})
                self.assertEqual(ref.open_calls(old),[])

    def test_parallel_tools_and_final_reply(self):
        for p,ctor in PROVIDERS.items():
            calls=[("a","fixture_add",'{"a":3,"b":9}'),("b","fixture_echo",'{"text":"hola 🧊"}'),("c","bash",'{"command":"touch should-not-exist"}')]
            out,requests=self.invoke(p,[wire(p,calls),wire(p,text="final")])
            self.assertEqual((out["status"],out["rounds"],out["reply"]),("replied",2,"final"))
            self.assertEqual([t["result"] for t in out["tools"]],["12","hola 🧊","unknown tool bash"])
            self.assertEqual([t["executed"] for t in out["tools"]],[True,True,False])
            self.assertEqual(ctor().open_calls(out["items"]),[])
            sent=requests[1]["input" if p=="responses" else "messages"]
            self.assertEqual(ctor().open_calls(sent),[])
            self.assertEqual(len(out["fixture_usage"]),2)
            if p=="anthropic":
                self.assertEqual(len(sent[-1]["content"]),3)

    def test_resume_missing_then_refusal_discards_everything(self):
        for p,ctor in PROVIDERS.items():
            old=assistant(p,["lost"])
            out,requests=self.invoke(p,[wire(p,[("evil","fixture_echo",'{"text":"never"}')],refuse=True)],items=old)
            self.assertEqual((out["status"],out["repaired"],out["tools"]),("stopped_refusal",1,[]))
            self.assertNotIn("evil",json.dumps(out["items"]))
            self.assertEqual(ctor().open_calls(out["items"]),[])
            self.assertEqual(len(requests),1)

    def test_truncated_tool_never_runs_and_round_limit(self):
        for p,ctor in PROVIDERS.items():
            calls=[("a","fixture_echo",'{"text":"not run"}')]
            out,requests=self.invoke(p,[wire(p,calls,status="incomplete"),wire(p,text="ok")])
            self.assertEqual(out["status"],"replied")
            self.assertFalse(out["tools"][0]["executed"])
            self.assertEqual(ctor().open_calls(out["items"]),[])
            out,requests=self.invoke(p,[wire(p,calls)],rounds=1)
            self.assertEqual((out["status"],len(requests)),("stopped_max_turns",1))

    def test_empty_and_duplicate_ids(self):
        for p in PROVIDERS:
            out,requests=self.invoke(p,[wire(p),wire(p),wire(p)])
            self.assertEqual((out["status"],len(requests)),("error_empty",3))
            calls=[("dup","fixture_echo",'{"text":"a"}'),("dup","fixture_echo",'{"text":"b"}')]
            out,requests=self.invoke(p,[wire(p,calls)])
            self.assertEqual((out["status"],out["tools"],len(requests)),("error",[],1))

    def test_transport_error_and_cancel(self):
        out,_=self.invoke("responses",[sse({"type":"response.output_text.delta","delta":"incomplete"})])
        self.assertEqual((out["status"],out["failure"]["kind"],out["tools"]),("error","StreamInterrupted",[]))
        import time
        def stall(h):time.sleep(0.4);send(h,b"")
        out,_=self.invoke("responses",[stall],cancel=30)
        self.assertEqual((out["status"],out["tools"]),("interrupted",[]))

if __name__=="__main__":unittest.main()
