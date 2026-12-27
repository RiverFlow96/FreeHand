"""Native Workbench quota endpoint with a disposable Codex protocol peer."""
import copy
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest
from urllib.parse import urlsplit,parse_qs,urlencode

from contract import BIN
from auth_contract import state
from freehand import limits

SNAPSHOT={"limitId":"codex","planType":"plus",
          "primary":{"usedPercent":4,"windowDurationMins":300,"resetsAt":1896487151},
          "secondary":{"usedPercent":41.5,"windowDurationMins":10080,"resetsAt":1897074431}}
def fixture(email="ALICE@example.invalid",snapshot=None,**extra):
    return {"identity":{"result":{"account":{"type":"chatgpt","email":email,"secret":"do-not-echo-identity"}}},
            "limits":{"result":{"rateLimits":{"primary":{"usedPercent":99}},"rateLimitsByLimitId":{"codex":snapshot if snapshot is not None else SNAPSHOT}}},**extra}

class QuotaContract(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(prefix="quota-contract-")
        self.root=Path(self.tmp.name);self.auth=self.root/"auth";self.auth.mkdir(mode=0o700)
        self.home=self.root/"home";self.home.mkdir(mode=0o700)
        self.lab=self.root/"lab"
        self.env={"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"","CODEX_HOME":str(self.home/"never"),"LANG":"C.UTF-8"}
        self.original=state()
        proc=subprocess.run([BIN,"auth-lab-init",str(self.auth)],input=json.dumps(self.original),text=True,cwd=self.home,env=self.env,capture_output=True,timeout=5)
        self.assertEqual(proc.returncode,0,proc.stderr)
        self.process=None
    def start(self,spec=None,timeout=1000):
        self.process=subprocess.Popen([BIN,"web-lab-quota",str(self.lab),str(self.auth),str(timeout)],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,cwd=self.home,env=self.env)
        self.process.stdin.write(json.dumps(spec if spec is not None else fixture()));self.process.stdin.close();self.process.stdin=None
        line=self.process.stdout.readline().strip()
        self.assertTrue(line,self.process.stderr.read() if self.process.poll() is not None else "")
        u=urlsplit(line);self.assertEqual(u.hostname,"127.0.0.1")
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]
    def stop(self):
        if self.process is not None:
            self.process.terminate();self.process.communicate(timeout=5);self.process=None
    def tearDown(self):
        self.stop();self.assertEqual(list(self.home.iterdir()),[]);self.tmp.cleanup()
    def call(self,path,body=None,expected=200,auth=True,headers=None):
        h={"Authorization":"Bearer "+self.token} if auth else {}
        h.update(headers or {})
        if body is not None:h["Content-Type"]="application/json"
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request("POST" if body is not None else "GET",path,body=json.dumps(body) if body is not None else None,headers=h)
            r=c.getresponse();raw=r.read();self.assertEqual(r.status,expected,raw);return json.loads(raw)
        finally:c.close()
    def row(self,**query):
        result=self.call("/api/workbench/limits?"+urlencode(query))
        self.assertEqual(len(result["items"]),1,result)
        r=result["items"][0]
        for secret in ["example.invalid","do-not-echo-identity","fixture-access","fixture-refresh","fixture-client"]:self.assertNotIn(secret,json.dumps(r))
        self.assertTrue(r["fixture"]);self.assertIn("fixture",r["service"])
        return r
    def mutate(self,fn):
        data=json.loads((self.auth/"auth.json").read_text())
        fn(data);temp=self.auth/"auth.tmp"
        temp.write_text(json.dumps(data));temp.chmod(0o600);os.replace(temp,self.auth/"auth.json")
    def test_correct_two_windows_and_account_label(self):
        self.start(fixture(mode="noise"))
        r=self.row();self.assertEqual(r["state"],"ok");self.assertEqual(r["plan"],"plus");self.assertEqual(r["account_match"],"email")
        self.assertEqual(r["windows"],limits._codex_windows(SNAPSHOT))
        state=self.call("/api/state");self.assertEqual(state["service"],r["service"]);self.assertEqual(state["chatgpt_account"],"alice")
        sid=self.call("/api/sessions",{"no_project":True,"chatgpt_account":"alice"})["id"]
        page=self.call(f"/api/sessions/{sid}?history=recent")
        self.assertEqual(page["state"]["service"],r["service"]);self.assertEqual(page["state"]["chatgpt_account"],"alice")
        self.assertEqual(self.row(session=sid,account="alice")["windows"],r["windows"])
        self.assertEqual(self.row()["checked"],r["checked"])
        self.assertEqual(self.original,json.loads((self.auth/"auth.json").read_text()))
    def test_bound_account_hides_other_accounts(self):
        self.start();a=self.call("/api/sessions",{"chatgpt_account":"alice"})["id"];b=self.call("/api/sessions",{"chatgpt_account":"bob"})["id"]
        self.call("/api/sessions",{"chatgpt_account":"nonexistent"},expected=404)
        self.assertEqual(self.row(session=a)["state"],"ok")
        r=self.row(session=b);self.assertEqual(r["state"],"account_mismatch");self.assertNotIn("windows",r)
        self.call("/api/workbench/limits?session="+b+"&account=alice",expected=409)
        self.call("/api/workbench/limits?account=unknown",expected=404)
    def test_default_switch_invalidates_cache_and_pinned_session(self):
        self.start()
        a=self.call("/api/sessions",{"chatgpt_account":"alice"})["id"]
        d=self.call("/api/sessions",{})["id"]
        self.assertEqual(self.row()["state"],"ok")
        self.mutate(lambda data:data.update(active="bob"))
        self.assertEqual(self.call("/api/state")["chatgpt_account"],"bob")
        self.assertEqual(self.call(f"/api/sessions/{d}")["state"]["chatgpt_account"],"bob")
        self.assertEqual(self.row()["state"],"account_mismatch")
        self.call("/api/workbench/limits?session="+d+"&account=alice",expected=409)
        self.assertEqual(self.row(session=a)["state"],"ok")
    def test_transient_error_marks_last_report_without_inventing_new_measurement(self):
        self.start(fixture(after_first=fixture(mode="close")))
        first=self.row();cached=self.row()
        self.assertEqual(cached,first)
        stale=self.row(fresh=1);self.assertTrue(stale["stale"]);self.assertEqual(stale["checked"],first["checked"]);self.assertEqual(stale["windows"],first["windows"])
    def test_account_mismatch_does_not_show_previous_quota_even_on_refresh(self):
        self.start(fixture(after_first=fixture(email="bob@example.invalid")))
        self.assertEqual(self.row()["state"],"ok")
        r=self.row(fresh=1);self.assertEqual(r["state"],"account_mismatch");self.assertNotIn("windows",r)
    def test_other_account_generic_error_cannot_reuse_cached_numbers(self):
        bad=fixture(email="bob@example.invalid");bad["limits"]={"error":{"message":"temporary failure"}}
        self.start(fixture(after_first=bad));self.assertEqual(self.row()["state"],"ok")
        r=self.row(fresh=1);self.assertEqual(r["state"],"account_mismatch");self.assertNotIn("windows",r)

    def test_signed_out_does_not_show_previous_quota(self):
        bad=fixture();bad["limits"]={"error":{"message":"401 unauthorized private-response"}}
        self.start(fixture(after_first=bad));self.assertEqual(self.row()["state"],"ok")
        r=self.row(fresh=1);self.assertEqual(r["state"],"signed_out");self.assertNotIn("windows",r);self.assertNotIn("private-response",json.dumps(r))
    def test_invalid_and_missing_limits_never_estimated(self):
        snap={"planType":"plus","primary":{"usedPercent":True},"secondary":{"usedPercent":{"$int":"55"}}}
        self.start(fixture(snapshot=snap));r=self.row();self.assertEqual(r["state"],"error");self.assertNotIn("windows",r)
    def test_fallback_rate_limits_and_missing_reset(self):
        spec=fixture();spec["limits"]={"result":{"rateLimits":{"primary":{"usedPercent":120,"windowDurationMins":300}}}}
        self.start(spec);self.assertEqual(self.row()["windows"],[{"id":"primary","used_percent":100.0,"minutes":300,"resets_at":None}])
    def test_failed_peer_is_bounded(self):
        for mode in ["stall","oversize","close","init_error"]:
            with self.subTest(mode=mode):
                self.start(fixture(mode=mode),timeout=250)
                t=time.monotonic();r=self.row();self.assertLess(time.monotonic()-t,2);self.assertEqual(r["state"],"error");self.assertNotIn("windows",r);self.stop()
    def test_no_login_hides_row_and_cache(self):
        self.start();self.assertEqual(self.row()["state"],"ok")
        self.mutate(lambda data:data["accounts"]["alice"].pop("refresh_token"))
        self.assertEqual(self.call("/api/workbench/limits"),{"items":[]})
    def test_account_switch_during_lookup_discards_answer(self):
        self.start(fixture(delay_ms=500),timeout=2000)
        with __import__("concurrent.futures").futures.ThreadPoolExecutor() as pool:
            sid=self.call("/api/sessions",{})["id"]
            pending=pool.submit(self.row,session=sid,account="alice");time.sleep(.20)
            self.mutate(lambda d:d.update(active="bob"))
            r=pending.result(3);self.assertEqual(r["state"],"error");self.assertNotIn("windows",r)
        self.assertEqual(self.row()["state"],"account_mismatch")
    def test_bearer_and_origin_protect_quota(self):
        self.start();self.call("/api/workbench/limits",auth=False,expected=403)
        self.call("/api/workbench/limits",headers={"Origin":"https://evil.invalid"},expected=403)
        sid=self.call("/api/sessions",{})["id"];ticket=self.call("/api/ticket?scope=/api/sessions/"+sid+"/")["ticket"]
        self.call("/api/workbench/limits?ticket="+ticket,auth=False,expected=403)
if __name__=="__main__":unittest.main(verbosity=2)
