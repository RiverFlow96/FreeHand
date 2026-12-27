"""Real bounded native fixture subprocesses: no shell, model or external access."""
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
from contract import BIN
from provider_contract import Fixture,send
from lab_agent_contract import reply


def env(home):
    return {**os.environ,"HOME":str(home),"USERPROFILE":str(home),"FREEHAND_HOME":str(home),"PATH":"",
            "OPENAI_API_KEY":"SYNTHETIC-SECRET-NEVER-READ","ANTHROPIC_API_KEY":"SYNTHETIC","UNSAFE_TEST_ENV":"x"}


@unittest.skipUnless(os.name=="posix","Unix process group fixture")
class ProcessContract(unittest.TestCase):
    def invoke(self,args,cancel=0,ok=True):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)/"lab";home=Path(tmp)/"home";home.mkdir()
            p=subprocess.run([BIN,"process-fixture",str(root),str(cancel)],input=json.dumps(args),text=True,capture_output=True,env=env(home),cwd=home,timeout=6)
            self.assertEqual(p.returncode==0,ok,p.stderr)
            self.assertEqual(list(root.iterdir()),[]);self.assertEqual(list(home.iterdir()),[])
            return json.loads(p.stdout) if ok else p.stderr

    def test_stdout_stderr_literal_and_environment(self):
        out=self.invoke({"operation":"echo","text":"hola 🦊; $(touch never)","stderr":"aviso"})
        self.assertEqual((out["status"],out["exit_code"],out["stdout"],out["stderr"]),("exited",0,"hola 🦊; $(touch never)","aviso"))
        out=self.invoke({"operation":"inspect"})
        meta=json.loads(out["stdout"])
        self.assertTrue(meta["cwd"].startswith("native-process-"))
        self.assertEqual(meta["environment_keys"],["HOME","LANG","PATH","TMPDIR"])
        self.assertEqual(self.invoke({"operation":"exit","code":7})["exit_code"],7)

    def test_limits_timeout_and_cancel(self):
        out=self.invoke({"operation":"burst","bytes":100000,"output_limit":1024})
        self.assertEqual((out["status"],out["truncated"],len(out["stdout"])),("output_limit",True,1024))
        out=self.invoke({"operation":"sleep","millis":5000,"timeout_ms":120})
        self.assertEqual(out["status"],"timeout");self.assertLess(out["duration_ms"],2000)
        out=self.invoke({"operation":"sleep","millis":5000,"timeout_ms":3000},cancel=150)
        self.assertEqual(out["status"],"cancelled");self.assertLess(out["duration_ms"],2000)

    def test_group_cancel_descendant(self):
        out=self.invoke({"operation":"fanout","millis":5000,"timeout_ms":600},cancel=400)
        self.assertEqual(out["status"],"cancelled")
        descendant=int(out["stdout"].strip())
        if Path("/proc").is_dir():
            for pid in (out["pid"],descendant):
                path=Path(f"/proc/{pid}/stat")
                deadline=time.monotonic()+1
                while path.exists() and time.monotonic()<deadline:
                    try:
                        if path.read_text().rsplit(")",1)[1].split()[0]=="Z":break
                    except FileNotFoundError:break
                    time.sleep(.02)
                if path.exists():self.assertEqual(path.read_text().rsplit(")",1)[1].split()[0],"Z")

    def test_disallow_command_and_nonempty_workspace(self):
        for args in [{"operation":"bash","text":"touch never"},{"operation":"sleep","millis":900000},
                    {"operation":"echo","text":"ok","cwd":"/tmp"},{"operation":"echo","text":"ok","timeout_ms":100000},
                    {"operation":"burst","bytes":100,"output_limit":0}]:
            self.invoke(args,ok=False)
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);f=root/"original";f.write_text("untouched")
            p=subprocess.run([BIN,"process-fixture",str(root),"0"],input='{"operation":"echo","text":"x"}',text=True,capture_output=True,timeout=5)
            self.assertNotEqual(p.returncode,0);self.assertEqual(f.read_text(),"untouched")
            self.assertEqual(list(root.iterdir()),[f])

    @unittest.skipUnless(Path("/proc").is_dir() and os.uname().sysname=="Linux","Linux parent-death signal")
    def test_parent_kill_stops_fixed_child_and_descendant(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)/"lab";home=Path(tmp)/"home";home.mkdir()
            p=subprocess.Popen([BIN,"process-fixture",str(root),"0"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=env(home),cwd=home)
            p.stdin.write('{"operation":"fanout","millis":10000,"timeout_ms":10000}');p.stdin.close()
            deadline=time.monotonic()+3;receipt=None
            while time.monotonic()<deadline:
                for path in root.glob("native-process-*/fixture-pids.json"):
                    try:receipt=json.loads(path.read_text())
                    except (FileNotFoundError,json.JSONDecodeError):pass
                if receipt:break
                time.sleep(.02)
            try:
                self.assertIsNotNone(receipt,"expected fixture grandchild receipt")
                direct={receipt["pid"]};desc={receipt["descendant"]}
                self.assertTrue(all(Path(f"/proc/{pid}/stat").exists() for pid in direct|desc),"owned subprocesses not observable")
            finally:p.kill();p.wait(timeout=5);p.stdout.close();p.stderr.close()
            for pid in direct|desc:
                path=Path(f"/proc/{pid}/stat");deadline=time.monotonic()+2
                while path.exists() and time.monotonic()<deadline:
                    try:
                        if path.read_text().rsplit(")",1)[1].split()[0]=="Z":break
                    except FileNotFoundError:break
                    time.sleep(.02)
                if path.exists():self.assertEqual(path.read_text().rsplit(")",1)[1].split()[0],"Z")

    def test_workbench_process_checkpoint_and_cancel(self):
        script=[
            reply("execute",[("p","fixture_process",'{"operation":"echo","text":"literal","stderr":"notice"}')]),reply("done"),
            reply("sleep",[("q","fixture_process",'{"operation":"sleep","millis":5000,"timeout_ms":6000}')]),]
        def handler(h):
            content=script.pop(0) if script else {"error":"unexpected"}
            send(h,json.dumps(content).encode(),ctype="application/json")
        f=Fixture(handler)
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)/"lab";home=Path(tmp)/"home";home.mkdir()
            p=subprocess.Popen([BIN,"web-lab-process",str(root),str(f.port)],stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=env(home),cwd=home)
            u=urlsplit(p.stdout.readline().strip());token=parse_qs(u.query)["token"][0]
            def call(path,body=None):
                c=http.client.HTTPConnection("127.0.0.1",u.port,timeout=5)
                try:
                    c.request("GET" if body is None else "POST",path,body=None if body is None else json.dumps(body),headers={"Authorization":"Bearer "+token,"Content-Type":"application/json"})
                    r=c.getresponse();raw=r.read();self.assertEqual(r.status,200,raw);return json.loads(raw)
                finally:c.close()
            def wait(predicate):
                deadline=time.monotonic()+6
                while time.monotonic()<deadline:
                    v=call("/api/sessions/"+sid)
                    if predicate(v):return v
                    time.sleep(.025)
                self.fail("fixture not settled")
            try:
                sid=call("/api/sessions",{})["id"]
                call(f"/api/sessions/{sid}/message",{"text":"run"})
                result=wait(lambda v:not v["state"]["busy"])
                tool=next(e for e in result["history"] if e["type"]=="tool")
                self.assertEqual((tool["status"],json.loads(tool["output"])["stderr"]),("exited","notice"))
                self.assertEqual(len(f.requests[0][2]["tools"]),3)
                d=root/"sessions"/sid
                rows=[json.loads(x) for x in (d/"log/journal.jsonl").read_text().splitlines()]
                self.assertEqual([r["kind"] for r in rows if r["kind"] in ("tool_call","tool_result")],["tool_call","tool_result"])
                self.assertEqual([r["process"]["stdout"] for r in rows if r["kind"]=="tool_result"],["literal"])
                self.assertTrue(any(i.get("type")=="function_call_output" and json.loads(i["output"])["stdout"]=="literal" for i in f.requests[1][2]["input"]))
                call(f"/api/sessions/{sid}/message",{"text":"stop"})
                wait(lambda v:v["state"]["busy"] and list(root.glob("native-process-*")) and any(e.get("name")=="fixture_process" and not e.get("done") for e in v["history"]))
                call(f"/api/sessions/{sid}/interrupt",{})
                final=wait(lambda v:not v["state"]["busy"])
                self.assertEqual(final["history"][-1]["status"],"interrupted")
                self.assertEqual([e["status"] for e in final["history"] if e["type"]=="tool"],["exited","cancelled"])
                self.assertEqual(len(f.requests),3)
                self.assertFalse(list(root.glob("native-process-*")))
                self.assertEqual(list(home.iterdir()),[])
            finally:p.terminate();p.communicate(timeout=5);f.close()

if __name__=="__main__":unittest.main()
