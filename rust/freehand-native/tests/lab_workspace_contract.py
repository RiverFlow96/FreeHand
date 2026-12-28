"""Actual native agent in the explicitly approved, session-local workspace fixture."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import unittest
from urllib.parse import urlsplit, parse_qs
from freehand.runtime.providers import Responses
from lab_agent_contract import reply
import lab_agent_contract
AgentLabContract=lab_agent_contract.AgentLabContract
from contract import BIN


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def work(call_id, operation, **fields):
    return (call_id, "fixture_workspace", json.dumps({"operation": operation, **fields}))


class WorkspaceContract(unittest.TestCase):
    setUp=AgentLabContract.setUp
    handle=AgentLabContract.handle
    stop=AgentLabContract.stop
    tearDown=AgentLabContract.tearDown
    request=AgentLabContract.request
    create=AgentLabContract.create
    page=AgentLabContract.page
    message=AgentLabContract.message
    wait_idle=AgentLabContract.wait_idle
    stream=AgentLabContract.stream
    files=AgentLabContract.files

    def start(self, approved=True, mode="web-lab-workspace"):
        env={**os.environ,"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"","OPENAI_API_KEY":"NEVER-SEND"}
        command=[BIN,mode,str(self.root),str(self.fixture.port)]
        if approved:command+=["--operator-approved"]
        self.proc=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=self.home,env=env)
        u=urlsplit(self.proc.stdout.readline().strip())
        self.assertEqual(u.hostname,"127.0.0.1")
        self.port=u.port
        self.token=parse_qs(u.query)["token"][0]

    def run_tools(self,s,calls):
        self.script=[reply("",calls),reply("finished")]
        self.message(s,"synthetic workspace task")
        p=self.wait_idle(s)
        items=self.fixture.requests[-1][2]["input"]
        outputs=[x["output"] for x in items if x["type"]=="function_call_output"]
        self.assertEqual(len(outputs[-len(calls):]),len(calls))
        return outputs[-len(calls):],p

    def workspace(self,s):
        return self.root/"sessions"/s/"fixture-workspace"

    def test_create_read_revision_replace_list_restart_and_sse(self):
        s=self.create(); text="first 🔥\n"
        c,event=self.stream(s,0);self.assertEqual(event()["type"],"hello")
        results,p=self.run_tools(s,[work("a","create",name="sample.py",text=text),work("b","read",name="sample.py"),work("c","replace",name="sample.py",text="second",expected_sha256=sha(text)),work("d","list")])
        try:
            events=[]
            while not events or events[-1]["type"]!="idle":events.append(event())
            self.assertEqual([e["output"] for e in events if e["type"]=="tool_end"],results)
        finally:c.close()
        self.assertEqual(json.loads(results[0])["sha256"],sha(text))
        self.assertEqual(json.loads(results[1])["text"],text)
        self.assertEqual(json.loads(results[2])["sha256"],sha("second"))
        self.assertEqual(json.loads(results[3]),{"files":["sample.py"]})
        self.assertEqual((self.workspace(s)/"sample.py").read_text(),"second")
        req=self.fixture.requests[0][2]
        self.assertEqual({t["name"] for t in req["tools"]},{"fixture_workspace","fixture_process","fixture_add","fixture_echo"})
        self.assertNotIn("NEVER-SEND",json.dumps(req))
        self.stop();self.start()
        self.assertEqual(self.page(s)["history"],p["history"])
        # Fresh explicit turn; earlier write calls are answered and never replayed.
        results,_=self.run_tools(s,[work("e","read",name="sample.py")])
        self.assertEqual(json.loads(results[0])["text"],"second")
        _,items,_=self.files(s)
        self.assertEqual(Responses().open_calls(items),[])

    def test_reject_escape_and_invalid_mutations(self):
        s=self.create()
        self.run_tools(s,[work("a","create",name="sample.txt",text="keep")])
        d=self.workspace(s);other=Path(self.tmp.name)/"outside.txt";other.write_text("outside")
        (d/"link.txt").symlink_to(other)
        os.link(other,d/"hard.txt")
        os.mkfifo(d/"fifo.txt")
        (d/"auth.json").write_text("secret")
        calls=[work("b","replace",name="sample.txt",text="bad",expected_sha256="0"*64),
               work("c","create",name="sample.txt",text="bad"),
               work("d","read",name="../outside.txt"),
               work("e","create",name=str(other),text="bad"),
               work("f","read",name="link.txt"),
               work("g","replace",name="hard.txt",text="bad",expected_sha256=sha("outside")),
               work("h","read",name="fifo.txt"),
               work("i","read",name="auth.json"),
               work("j","delete",name="sample.txt"),
               work("k","create",name="big.txt",text="x"*65537),
               work("l","create",name="other.txt",text="bad",cwd=str(other.parent))]
        results,p=self.run_tools(s,calls)
        self.assertTrue(all(x.startswith("fixture_workspace:") for x in results),results)
        self.assertEqual((d/"sample.txt").read_text(),"keep")
        self.assertEqual(other.read_text(),"outside")
        self.assertFalse((d/"big.txt").exists())
        self.assertFalse((d/"other.txt").exists())
        self.assertTrue(all(e.get("ok") is False for e in p["history"] if e["type"]=="tool" and e["output"] in results))

    def test_session_isolation_and_replaced_root_refused(self):
        a=self.create();b=self.create()
        self.run_tools(a,[work("a","create",name="private.txt",text="session a")])
        out,_=self.run_tools(b,[work("b","list"),work("c","read",name="private.txt")])
        self.assertEqual(json.loads(out[0]),{"files":[]})
        self.assertTrue(out[1].startswith("fixture_workspace:"))
        self.run_tools(b,[work("d","create",name="private.txt",text="session b")])
        self.assertEqual((self.workspace(a)/"private.txt").read_text(),"session a")
        original=self.workspace(a);original.rename(original.with_name("old"))
        original.mkdir();(original/"private.txt").write_text("replacement")
        before=len(self.fixture.requests)
        self.message(a,"must refuse",expected=403)
        self.assertEqual(len(self.fixture.requests),before)
        self.assertEqual((original/"private.txt").read_text(),"replacement")

    def test_crash_after_completed_write_and_interruption_no_replay(self):
        s=self.create()
        self.script=[reply("",[work("a","create",name="note.txt",text="once")]),"wait"]
        self.message(s,"create once")
        self.assertTrue(self.reached.wait(3))
        self.assertEqual((self.workspace(s)/"note.txt").read_text(),"once")
        self.proc.kill();self.proc.communicate(timeout=5);self.release.set()
        self.start()
        self.assertEqual(self.page(s)["history"][-1]["status"],"interrupted")
        _,items,_=self.files(s)
        self.assertEqual(Responses().open_calls(items),[])
        results,_=self.run_tools(s,[work("b","read",name="note.txt")])
        self.assertEqual(json.loads(results[0])["text"],"once")

    def test_missing_opt_in_and_nonlab_rejected(self):
        self.stop()
        other=Path(self.tmp.name)/"other";other.mkdir();(other/"keep").write_text("unchanged")
        for cmd in ([BIN,"web-lab-workspace",str(other),str(self.fixture.port),"--operator-approved"],
                    [BIN,"web-lab-workspace",str(self.root),str(self.fixture.port)]):
            p=subprocess.run(cmd,capture_output=True,text=True,timeout=5)
            self.assertNotEqual(p.returncode,0)
        self.assertEqual((other/"keep").read_text(),"unchanged")
        self.assertEqual(list(other.iterdir()),[other/"keep"])
        self.start(approved=False,mode="web-lab-agent")
        s=self.create()
        out,_=self.run_tools(s,[work("a","create",name="no.txt",text="no")])
        self.assertIn("unknown tool",out[0])
        self.assertFalse(self.workspace(s).exists())


if __name__=="__main__":
    del AgentLabContract
    unittest.main()
