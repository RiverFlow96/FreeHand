"""Independent graphical-account manager HTTP contracts with signed local TLS.

No actual provider account or graphical browser sign-in is used.
"""
import http.client
import json
import os
from pathlib import Path
import subprocess
import shutil
import tempfile
import time
import unittest
from urllib.parse import parse_qs, urlsplit

from contract import BIN
import signed_oauth_contract as signed


class AccountManagerContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        signed.SignedOAuthContract.setUpClass()
        for name in ("ca","certdir","key","jwk"):
            setattr(cls,name,getattr(signed.SignedOAuthContract,name))

    @classmethod
    def tearDownClass(cls):
        signed.SignedOAuthContract.tearDownClass()

    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.auth=self.root/"auth";self.auth.mkdir(mode=0o700)
        self.home=self.root/"ambient";self.home.mkdir(mode=0o700)
        self.marker=self.auth/".native-signed-oauth-fixture"
        self.marker.write_text("native-signed-oauth-fixture-v1");self.marker.chmod(0o600)
        self.notice=self.auth/".native-account-manager-test-url"
        self.env={"HOME":str(self.home),"PATH":"","FREEHAND_HOME":str(self.home),
                  "OPENAI_API_KEY":"LAB-ONLY-ambient"}
        self.servers=[]
        self.process=None
        self.addCleanup(self.stop)

    def stop(self):
        if self.process is not None:
            self.process.terminate()
            self.process.communicate(timeout=5)
            self.process=None
        for peer in reversed(self.servers):peer.close()
        self.servers.clear()
        self.assertEqual(list(self.home.iterdir()),[])

    def peer(self,**opts):
        return signed.SignedOAuthContract.peer(self,**opts)

    def start(self,**opts):
        peer,ctx=self.peer(**opts)
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca}
        self.spec=spec
        self.process=subprocess.Popen([BIN,"web-account-manager-fixture",str(self.auth)],
             stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,
             env=self.env,cwd=self.home)
        self.process.stdin.write(json.dumps(spec));self.process.stdin.close();self.process.stdin=None
        line=self.process.stdout.readline().strip()
        self.assertTrue(line,self.process.stderr.read() if self.process.poll() is not None else "")
        url=urlsplit(line);self.assertEqual(url.hostname,"127.0.0.1")
        self.port=url.port;self.token=parse_qs(url.query)["token"][0]
        self.origin=f"http://127.0.0.1:{self.port}"
        return peer,ctx

    def request(self,path="/api/accounts",body=None,expected=200,auth=True,headers=None,raw=None,method=None):
        h={}
        if auth:h["Authorization"]="Bearer "+self.token
        if body is not None or raw is not None:
            h.update({"Origin":self.origin,"Content-Type":"application/json"})
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request(method or ("GET" if body is None and raw is None else "POST"),
                      path,body=raw if raw is not None else json.dumps(body) if body is not None else None,headers=h)
            r=c.getresponse();data=r.read()
            self.assertEqual(r.status,expected,data)
            for secret in (signed.TOKEN,signed.REFRESH,signed.CODE,"LAB-ONLY-ambient","authorization_url",
                           "id_token_hint","code_verifier","code_challenge"):
                self.assertNotIn(secret.encode(),data)
            return (json.loads(data),dict(r.getheaders())) if path.startswith("/api/") else (data,dict(r.getheaders()))
        finally:c.close()

    def state(self):
        return self.request()[0]

    def act(self,action,expected=200,**kwargs):
        return self.request("/api/accounts/action",{"action":action,**kwargs},expected)[0]

    def wait(self,status,timeout=5):
        end=time.monotonic()+timeout
        while time.monotonic()<end:
            state=self.state()
            if state["operation"]["status"]==status:return state
            if state["operation"]["status"] in ("done","failed","cancelled") and status not in ("done","failed","cancelled"):
                self.fail(f"Unexpected terminal operation: {state['operation']}")
            time.sleep(.035)
        self.fail(f"Timed out waiting for {status}: {self.state()['operation']}")

    def complete(self,ctx,client=signed.CLIENT):
        self.wait("awaiting_browser")
        q={k:v[0] for k,v in parse_qs(urlsplit(self.notice.read_text()).query).items()}
        ctx["q"]=q
        self.assertEqual(signed.SignedOAuthContract.callback(self,q,client=client),200)

    def test_page_routes_and_same_origin_authorization(self):
        peer,_=self.start()
        page,headers=self.request("/",auth=False)
        self.assertIn(b"ChatGPT accounts",page)
        self.assertIn(b"/native-accounts.js",page)
        self.assertIn("frame-ancestors 'none'",headers["content-security-policy"])
        self.assertEqual(headers["cache-control"],"no-store")
        js,_=self.request("/native-accounts.js",auth=False)
        self.assertIn(b"api/accounts/action",js)
        self.request("/api/accounts",expected=403,auth=False)
        self.request("/api/accounts",expected=403,headers={"Origin":"https://malicious.invalid"})
        self.request("/api/accounts",expected=403,headers={"Host":"evil.invalid"})
        self.request("/api/accounts/action",{"action":"login"},expected=403,headers={"Origin":"http://localhost:12345"})
        self.request("/api/accounts/action",{"action":"login"},expected=403,headers={"Origin":""})
        self.request("/api/accounts/action",{"action":"login"},expected=403,headers={"Content-Type":"text/plain"})
        self.act("login",expected=400,origin="https://evil.invalid")
        self.act("login",expected=400,path=str(self.home))
        self.act("logout",expected=400,subject="a")
        self.request("/api/accounts/action",raw=b"x"*4097,expected=400)
        self.request("/api/sessions",{},expected=404)
        self.assertEqual(peer.requests,[])
        self.assertEqual(self.state()["operation"]["status"],"idle")

    def test_registration_reauth_select_logout(self):
        peer,ctx=self.start()
        data={"active":"other","accounts":{"other":{"email":"other@example.invalid","client_id":"oaiapp_other",
                   "refresh_token":"LAB-ONLY-other","plan_usage":True}}}
        path=self.auth/"auth.json";path.write_text(json.dumps(data));path.chmod(0o600)
        op=self.act("login");self.assertTrue(op["busy"])
        self.complete(ctx)
        state=self.wait("done")
        self.assertEqual(state["active"],"other")
        users={a["id"]:a for a in state["accounts"]}
        self.assertTrue(users["lab-user"]["ready"])
        self.assertEqual(users["lab-user"]["email"],"lab-user@example.invalid")
        self.assertFalse(self.notice.exists())
        self.assertEqual(json.loads(path.read_text())["accounts"]["other"],data["accounts"]["other"])
        self.act("select",subject="lab-user");self.assertEqual(self.wait("done")["active"],"lab-user")
        self.act("reauth",subject="lab-user");self.complete(ctx,client=None)
        self.assertTrue(self.wait("done")["operation"]["outcome"]["ready"])
        self.act("logout",expected=400,subject="lab-user",confirm=False)
        self.act("logout",subject="lab-user",confirm=True)
        state=self.wait("done");self.assertTrue(state["operation"]["outcome"]["revoked"])
        self.assertEqual(state["active"],"lab-user")
        self.assertFalse({a["id"]:a for a in state["accounts"]}["lab-user"]["signed_in"])
        self.assertEqual(json.loads(path.read_text())["accounts"]["other"],data["accounts"]["other"])
        self.assertEqual([r[0] for r in peer.requests],["/api/accounts/oauth/token","/.well-known/jwks.json",
            "/api/accounts/oauth/token","/.well-known/jwks.json","/.well-known/openid-configuration","/api/revoke"])

    def test_competing_manager_same_directory_refused(self):
        peer,_=self.start()
        result=subprocess.run([BIN,"web-account-manager-fixture",str(self.auth)],
                              input=json.dumps(self.spec),capture_output=True,text=True,env=self.env,cwd=self.home,timeout=4)
        self.assertNotEqual(result.returncode,0)
        self.assertIn("Another account manager",result.stderr)
        self.assertEqual(peer.requests,[])
        self.assertEqual(self.state()["operation"]["status"],"idle")

    def test_single_operation_cancel_and_no_callback_replay(self):
        peer,_=self.start()
        op=self.act("login")
        self.wait("awaiting_browser")
        self.act("login",expected=409)
        self.act("select",expected=409,subject="absent")
        self.act("cancel",expected=409,id=op["id"]+1)
        revoked=self.act("cancel",id=op["id"]);self.assertEqual(revoked["status"],"cancelling")
        state=self.wait("cancelled");self.assertFalse(state["operation"]["busy"])
        self.assertFalse(self.notice.exists())
        self.assertFalse((self.auth/"auth.json").exists())
        self.assertEqual(peer.requests,[])
        self.act("cancel",expected=409,id=op["id"])

    def test_timeout_and_failed_signature_stay_unregistered(self):
        peer,ctx=self.start(mode="bad-signature")
        self.act("login");self.complete(ctx)
        state=self.wait("failed")
        self.assertIn("signature",state["operation"]["outcome"]["message"].lower())
        self.assertFalse((self.auth/"auth.json").exists())
        self.assertFalse(self.notice.exists())
        self.act("login");self.wait("awaiting_browser")
        state=self.wait("failed",timeout=6)
        self.assertIn("deadline",state["operation"]["outcome"]["message"].lower())
        self.assertFalse(self.notice.exists())
        self.assertEqual(len(peer.requests),2)

    @unittest.skipUnless(shutil.which("node"),"Node renderer test unavailable")
    def test_renderer_click_handlers_poll_and_confirmation(self):
        result=subprocess.run([shutil.which("node"),str(Path(__file__).with_name("native_accounts_ui_test.cjs"))],
                              capture_output=True,text=True,timeout=5)
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertIn("confirmed logout",result.stdout)

    def test_live_marker_rejected_without_network(self):
        result=subprocess.run([BIN,"web-account-manager",str(self.auth),"--operator-approved-oauth"],
                              env=self.env,cwd=self.home,capture_output=True,text=True,timeout=4)
        self.assertNotEqual(result.returncode,0)
        self.assertFalse((self.auth/"auth.json").exists())
        self.assertFalse(self.notice.exists())

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"),"desktop executable not supplied")
    def test_actual_desktop_manager_headless_only_fixture(self):
        peer,_=self.peer()
        spec=self.root/"spec.json"
        spec.write_text(json.dumps({"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca}));spec.chmod(0o600)
        bin=os.environ["FREEHAND_TAURI_BIN"]
        env=dict(self.env)
        if os.environ.get("FREEHAND_TAURI_LIBS"):env["LD_LIBRARY_PATH"]=os.environ["FREEHAND_TAURI_LIBS"]
        result=subprocess.run([bin,"--account-manager-fixture",str(self.auth),str(spec),"--headless-check"],
                              capture_output=True,text=True,env=env,cwd=self.home,timeout=5)
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertIn("Headless native account manager check passed",result.stdout)
        result=subprocess.run([bin,"--account-manager",str(self.auth),"--operator-approved-oauth","--headless-check"],
                              capture_output=True,text=True,env=env,cwd=self.home,timeout=5)
        self.assertNotEqual(result.returncode,0);self.assertEqual(peer.requests,[])
        self.assertFalse((self.auth/"auth.json").exists())
