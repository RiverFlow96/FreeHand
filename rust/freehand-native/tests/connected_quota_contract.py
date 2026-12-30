"""Exercise the production opt-in quota path against a local synthetic RPC executable.

No actual Codex binary, account or provider is opened; no chat/turn is submitted.
"""
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from urllib.parse import parse_qs, urlsplit, urlencode

from contract import BIN

PEER = r'''#!/usr/bin/python3
import json, os, pathlib, sys
root = pathlib.Path(os.environ["CODEX_HOME"])
assert pathlib.Path.cwd() == root
assert os.environ["HOME"] == str(root)
assert "OPENAI_API_KEY" not in os.environ
assert "CUSTOM_KEY" not in os.environ
assert sys.argv[1:] == ["app-server"]
mode = (root / "mode").read_text()
def receive(method, id=None):
    msg = json.loads(sys.stdin.readline())
    assert msg["method"] == method
    assert msg.get("id") == id
    with (root / "rpc.log").open("a") as log:
        log.write(method + "\n")
    return msg
def send(id, result):
    print(json.dumps({"id":id, "result":result}), flush=True)
receive("initialize", 0)
send(0, {})
receive("initialized")
assert receive("account/read",1)["params"] == {"refreshToken":False}
identity = {"account":{"type":"chatgpt", "planType":"plus", "email":"a@example.invalid","canary":"DO-NOT-RETURN"}}
if mode == "wrong":
    identity["account"]["email"]="b@example.invalid"
if mode == "api":
    identity["account"]["type"]="apiKey"
if mode == "workspace":
    identity["account"]["workspaceName"]="Other Workspace"
if mode == "team":
    identity["account"]["planType"]="team"
send(1,identity)
if mode in ("wrong","api","workspace","team"): sys.exit(0)
receive("account/rateLimits/read",2)
send(2,{"rateLimits":{"planType":"plus","primary":{"usedPercent":12,"windowDurationMins":300},
                      "secondary":{"usedPercent":45,"windowDurationMins":10080}}})
assert receive("account/read",3)["params"] == {"refreshToken":False}
if mode == "switch":
    identity["account"]["email"]="b@example.invalid"
send(3,identity)
'''


@unittest.skipUnless(os.name == "posix", "private Unix directory checks")
class ConnectedQuotaContract(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.auth, self.state, self.codex, self.ambient = [self.root / p for p in
                                                         ("auth","state","codex","ambient")]
        for p in (self.auth,self.state,self.codex,self.ambient):
            p.mkdir(mode=0o700)
        self.write(self.auth / "config.json", {"model":"gpt-6.3-astra","reasoning_effort":"high",
                   "provider":"openai-responses","auth":"chatgpt","chatgpt_account":"a"})
        self.data = {"active":"a","accounts":{k:{"email":k+"@example.invalid",
                      "access_token":"SYNTHETIC-ACCESS-"+k,"refresh_token":"SYNTHETIC-REFRESH-"+k,
                      "plan_usage":True} for k in ("a","b")}}
        self.write(self.auth / "auth.json", self.data)
        self.exe = self.root / "codex-peer"
        self.exe.write_text(PEER)
        self.exe.chmod(0o700)
        self.mode("ok")
        self.process = None
        self.addCleanup(self.stop)

    def mode(self, mode):
        (self.codex / "mode").write_text(mode)

    def write(self, path, value):
        path.write_text(json.dumps(value))
        path.chmod(0o600)

    def args(self, opt=True):
        args = [str(BIN),"web-connected-text",str(self.state),str(self.auth),
                "https://api.openai.com","-","--operator-approved-live"]
        if opt:
            args += ["--operator-approved-quota",str(self.exe),str(self.codex)]
        return args

    def start(self, opt=True):
        self.process = subprocess.Popen(self.args(opt), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
             text=True, cwd=self.ambient, env={"HOME":str(self.ambient),"PATH":"",
             "OPENAI_API_KEY":"SYNTHETIC-ENV-KEY","CUSTOM_KEY":"SYNTHETIC-ENV-KEY"})
        line = self.process.stdout.readline().strip()
        self.assertTrue(line, self.process.stderr.read() if self.process.poll() is not None else "")
        url = urlsplit(line)
        self.assertEqual(url.hostname,"127.0.0.1")
        self.port = url.port
        self.token = parse_qs(url.query)["token"][0]

    def stop(self):
        if self.process is not None:
            self.process.terminate()
            self.process.communicate(timeout=5)
            self.process = None
        self.assertEqual(list(self.ambient.iterdir()),[])

    def call(self,path,data=None,expected=200,authorized=True):
        headers = {"Authorization":"Bearer "+self.token} if authorized else {}
        if data is not None: headers["Content-Type"]="application/json"
        c = http.client.HTTPConnection("127.0.0.1",self.port,timeout=15)
        try:
            c.request("GET" if data is None else "POST",path,
                      body=None if data is None else json.dumps(data),headers=headers)
            r = c.getresponse()
            raw = r.read()
            self.assertEqual(r.status,expected,raw)
            for secret in (b"example.invalid",b"SYNTHETIC-ACCESS",b"SYNTHETIC-REFRESH",b"DO-NOT-RETURN"):
                self.assertNotIn(secret,raw)
            return json.loads(raw)
        finally:
            c.close()

    def row(self, **query):
        return self.call("/api/workbench/limits?"+urlencode(query))["items"][0]

    def log(self):
        p = self.codex / "rpc.log"
        return p.read_text().splitlines() if p.exists() else []

    def test_verified_quota_with_cache_and_session_pin(self):
        before = (self.auth / "auth.json").read_bytes()
        self.start()
        self.assertEqual(self.log(),[])
        self.call("/api/workbench/limits",expected=403,authorized=False)
        self.assertEqual(self.log(),[])
        sid = self.call("/api/sessions",{"no_project":True})["id"]
        row = self.row(session=sid,account="a")
        self.assertEqual(row["state"],"ok")
        self.assertEqual(row["service"], self.call("/api/state")["service"])
        self.assertEqual(row["account_match"],"email")
        self.assertEqual([w["minutes"] for w in row["windows"]],[300,10080])
        self.assertEqual([w["used_percent"] for w in row["windows"]],[12,45])
        self.assertNotIn("fixture",row)
        self.assertEqual(self.row(account="a"),row)
        self.assertEqual(self.log(),["initialize","initialized","account/read","account/rateLimits/read","account/read"])
        self.call("/api/workbench/limits?session="+sid+"&account=b",expected=409)
        self.assertEqual(len(self.log()),5)
        self.assertEqual((self.auth / "auth.json").read_bytes(),before)

    def test_wrong_account_and_api_key_never_request_limits(self):
        self.start()
        for mode in ("wrong","api","workspace","team"):
            self.mode(mode)
            row = self.row(fresh=1)
            self.assertEqual(row["state"],"account_mismatch")
            self.assertNotIn("windows",row)
        self.assertNotIn("account/rateLimits/read",self.log())

    def test_account_switch_during_read_removes_prior_windows(self):
        self.start()
        self.assertEqual(self.row()["state"],"ok")
        self.mode("switch")
        row = self.row(fresh=1)
        self.assertEqual(row["state"],"account_mismatch")
        self.assertNotIn("windows",row)
        self.assertEqual(self.row(),row)

    def test_freehand_revocation_invalidates_cache(self):
        self.start()
        self.assertEqual(self.row()["state"],"ok")
        self.data["accounts"]["a"]["plan_usage"]=False
        self.write(self.auth/"auth.json",self.data)
        row = self.row()
        self.assertEqual(row["state"],"account_mismatch")
        self.assertNotIn("windows",row)
        self.assertEqual(len(self.log()),5)

    def test_ambiguous_email_refuses_before_rpc(self):
        self.data["accounts"]["b"]["email"]="A@example.invalid"
        self.write(self.auth/"auth.json",self.data)
        self.start()
        self.assertEqual(self.row()["state"],"account_mismatch")
        self.assertEqual(self.log(),[])

    def test_terminal_quota_without_creating_turn(self):
        args = self.args()
        args[1]="quota-connected"
        before=(self.auth/"auth.json").read_bytes()
        out=subprocess.run(args,capture_output=True,text=True,timeout=15,cwd=self.ambient,
                           env={"HOME":str(self.ambient),"PATH":"","OPENAI_API_KEY":"SYNTHETIC-ENV-KEY"})
        self.assertEqual(out.returncode,0,out.stderr)
        row=json.loads(out.stdout)["items"][0]
        self.assertEqual(row["state"],"ok")
        self.assertNotIn("example.invalid",out.stdout)
        self.assertNotIn("DO-NOT-RETURN",out.stdout)
        self.assertEqual((self.auth/"auth.json").read_bytes(),before)
        self.assertEqual(len(self.log()),5)

    def test_no_opt_in_never_starts_codex(self):
        self.start(False)
        self.assertEqual(self.call("/api/workbench/limits")["items"],[])
        self.assertEqual(self.log(),[])

    def test_replaced_codex_directory_invalidates_cached_result(self):
        self.start()
        self.assertEqual(self.row()["state"],"ok")
        self.codex.rename(self.root/"old-codex")
        self.codex.mkdir(mode=0o700)
        row=self.row()
        self.assertEqual(row["state"],"account_mismatch")
        self.assertNotIn("windows",row)
        self.assertEqual(self.log(),[])

    def test_overlap_and_unapproved_permissions_refuse_startup(self):
        args=self.args()
        args[-1]=str(self.auth)
        out=subprocess.run(args,capture_output=True,text=True,timeout=5)
        self.assertNotEqual(out.returncode,0)
        self.exe.chmod(0o777)
        out=subprocess.run(self.args(),capture_output=True,text=True,timeout=5)
        self.assertNotEqual(out.returncode,0)
        self.assertEqual(self.log(),[])


if __name__=="__main__":
    unittest.main()
