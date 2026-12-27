"""Operator-selected fixed benign Bash commands, compared with the original tool.
No model invocation, no credentials, no untrusted fixture-selected commands.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from contract import BIN
from freehand.runtime import agent as runtime
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[3]/"tests"))
from fakes import make_session


@unittest.skipUnless(os.name=="posix" and Path("/bin/bash").exists(),"POSIX Bash")
class BashContract(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.base=Path(self.tmp.name)
        self.home=self.base/"home";self.home.mkdir()
        self.env={"HOME":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"/usr/bin:/bin","LANG":"C.UTF-8","RUST_ANYTHING_MODE":"old","SECRET_SYNTHETIC":"not_inherited"}
        self.counter=0
    def tearDown(self):self.tmp.cleanup()
    def native(self,args,limit=40000,cancel=0,approved=True):
        self.counter+=1;root=self.base/f"native-{self.counter}"
        cmd=[BIN,"bash-fixture",str(root),str(cancel)]+(["--operator-approved"] if approved else [])
        p=subprocess.run(cmd,input=json.dumps({"args":args,"tool_output_max_chars":limit}),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=15)
        if not approved:
            self.assertNotEqual(p.returncode,0);self.assertFalse(root.exists());return None
        self.assertEqual(p.returncode,0,p.stderr)
        return json.loads(p.stdout),root
    def original(self,args,limit=40000):
        root=self.base/f"original-{self.counter}";root.mkdir()
        with patch.dict(os.environ,self.env,clear=True):
            h=make_session(root,"http://127.0.0.1:1",tool_output_max_chars=limit,
                shell_environment_policy={"inherit":"none","set":{"HOME":str(self.home),"PATH":"/usr/bin:/bin","LANG":"C.UTF-8"}})
            a=runtime.Agent(h);a.start()
            why=runtime.invalid_arguments("bash",args)
            result=why if why is not None else a.tool_bash(args,1)
        logs=list((h/"log"/"outputs").glob("*.txt"))
        journal_file=h/"log"/"journal.jsonl"
        journal=[json.loads(x) for x in journal_file.read_text().splitlines()] if journal_file.exists() else []
        results=[j for j in journal if j.get("kind")=="tool_result" and j.get("tool")=="bash"]
        return result,logs,results
    def compare(self,args,limit=40000):
        n,root=self.native(args,limit)
        old,logs,journal=self.original(args,limit)
        if n["status"]=="not_run":
            self.assertEqual(n["result"],old);self.assertEqual(logs,[]);return n
        self.assertEqual(len(logs),1)
        normalize=lambda value,path: re.sub(r"\[exit (-?\d+), [\d.]+s\]",r"[exit \1, <time>]",value.replace(str(path),"<output>"))
        self.assertEqual(Path(n["output"]).read_bytes(),logs[0].read_bytes())
        delta=len(n["output"])-len(str(logs[0])) if logs[0].stat().st_size>4_000_000 else 0
        normalized=normalize(n["result"],n["output"])
        if delta:
            normalized=re.sub(r"(\d+) chars truncated",lambda m:f"{int(m.group(1))-delta} chars truncated",normalized)
        self.assertEqual(normalized,normalize(old,logs[0]))
        for k in ("exit_code","killed"):
            self.assertEqual(n["journal"][k],journal[-1][k],k)
        self.assertEqual(n["journal"]["chars"],journal[-1]["chars"]+delta)
        return n
    def test_output_order_exit_and_unicode_truncation(self):
        self.compare({"command":"printf 'alpha\\n'; printf 'stderr\\n' >&2; printf 'omega\\n'","timeout_s":3})
        self.compare({"command":"printf '%s' '🦊🍂Árbol'; exit 7","timeout_s":3},limit=4)
        self.compare({"command":"printf '\\377'","timeout_s":3})
        self.compare({"command":"true","timeout_s":3})
    def test_timeout_and_invalid_arguments(self):
        self.compare({"command":"printf 'before'; sleep 2; printf 'after'","timeout_s":1})
        for args in [{},{"timeout_s":2},{"command":"true","timeout_s":"bad"},{"command":"true","timeout_s":0},{"command":"true","timeout_s":86401}]:
            self.compare(args)
    def test_cwd_env_opt_in_and_cancel(self):
        out,root=self.native({"command":"pwd; printf 'hello' > a.txt; test -z \"$SECRET_SYNTHETIC\"","timeout_s":3})
        self.assertEqual((root/"work/a.txt").read_text(),"hello")
        self.assertTrue(out["result"].startswith(str(root/"work")))
        self.assertEqual(out["journal"]["exit_code"],0)
        out,root=self.native({"command":"sleep 3","timeout_s":4},cancel=100)
        self.assertEqual((out["status"],out["result"],out["journal"],out["bash_calls"]),("interrupted",None,None,0))
        self.native({"command":"true","timeout_s":1},approved=False)
    def test_large_output_original_byte_omission(self):
        out=self.compare({"command":"printf '%0*s' 4100000 ''","timeout_s":3},limit=200)
        self.assertGreater(Path(out["output"]).stat().st_size,4_000_000)
        self.assertIn("chars truncated",out["result"])
    def test_log_is_visible_before_process_completion(self):
        import time
        root=self.base/"live"
        p=subprocess.Popen([BIN,"bash-fixture",str(root),"0","--operator-approved"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=self.env,cwd=self.home)
        p.stdin.write(json.dumps({"args":{"command":"printf 'first\\n'; sleep 1; printf 'second\\n'","timeout_s":3}}));p.stdin.close()
        p.stdin=None
        outfile=root/"log/outputs/t001_c1.txt"
        try:
            deadline=time.monotonic()+.8
            while time.monotonic()<deadline:
                if outfile.exists() and outfile.read_bytes().endswith(b"first\n"):break
                time.sleep(.01)
            self.assertIsNone(p.poll(),"tool unexpectedly finished before first log check")
            self.assertTrue(outfile.read_bytes().endswith(b"first\n"))
            stdout,stderr=p.communicate(timeout=5);self.assertEqual(p.returncode,0,stderr)
            self.assertTrue(outfile.read_bytes().endswith(b"first\nsecond\n"))
            self.assertIn("first\nsecond",json.loads(stdout)["result"])
        finally:
            if p.poll() is None:p.terminate();p.communicate(timeout=5)

    def test_lab_cap(self):
        out,root=self.native({"command":"true","timeout_s":120})
        self.assertIn("disposable lab timeout limit",out["result"])
        self.assertEqual(out["status"],"not_run")
        self.assertEqual(list(root.iterdir()),[])

if __name__=="__main__":unittest.main()
