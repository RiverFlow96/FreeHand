"""Explicit synthetic account store, real HTTPS refresh form and provider request."""
import copy
import fcntl
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import unittest
from unittest.mock import patch

from freehand.runtime import auth
from provider_contract import msg,ready,sse
import tls_contract as tls
from tls_contract import TLSFixture,send,UUID
from contract import BIN

SCOPE="chatgpt.tokens.use.direct"
OFFICIAL="https://api.openai.com/v1"
ORIGIN="https://api.openai.com"

def state(expired=False):
    now=time.time()
    return {"active":"alice","accounts":{
        "alice":{"email":"alice@example.invalid","client_id":"fixture-client-a","access_token":"fixture-access-a","refresh_token":"fixture-refresh-a","scopes":["openid",SCOPE],"plan_usage":True,"expires_at":now+3600},
        "bob":{"email":"bob@example.invalid","client_id":"fixture-client-b","access_token":"fixture-access-b","refresh_token":"fixture-refresh-b","scopes":["openid",SCOPE],"plan_usage":True,"expires_at":now-20 if expired else now+3600}
    },"api_keys":{"FIXTURE_CUSTOM_KEY":"fixture-custom-api-key","ANTHROPIC_API_KEY":"fixture-anthropic-api-key"}}

def rotated(scope="openid "+SCOPE):
    return {"access_token":"fixture-new-access-b","refresh_token":"fixture-new-refresh-b","expires_in":3600,"token_type":"Bearer","scope":scope}

class AccountContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tls.TLSContract.setUpClass()
        cls.ca=tls.TLSContract.ca;cls.certs=tls.TLSContract.d
    @classmethod
    def tearDownClass(cls):tls.TLSContract.tearDownClass()
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(prefix="freehand-auth-lab-")
        self.root=Path(self.tmp.name);self.lab=self.root/"lab";self.lab.mkdir(mode=0o700)
        self.home=self.root/"unused";self.home.mkdir(mode=0o700)
        self.env={"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":"","LANG":"C.UTF-8",
                  "HTTPS_PROXY":"http://127.0.0.1:1","OPENAI_API_KEY":"ENV-NEVER-SEND","SSLKEYLOGFILE":str(self.home/"forbidden.keys")}
        self.servers=[]
    def tearDown(self):
        for f in reversed(self.servers):f.close()
        self.assertEqual(list(self.home.iterdir()),[])
        self.tmp.cleanup()
    def server(self,fn):
        s=TLSFixture(fn,self.certs/"server.pem",self.certs/"server.key");self.servers.append(s);return s
    def oauth(self,response=None,status=200):
        response=rotated() if response is None else response
        return self.server(lambda h:send(h,json.dumps(response).encode(),status=status,ctype="application/json"))
    def provider(self):
        return self.server(lambda h:send(h,sse(ready([msg("synthetic answer")]))))
    def run_cmd(self,args,spec,ok=True):
        p=subprocess.run([BIN,*args],input=json.dumps(spec),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=10)
        return self.check(p,ok)
    def check(self,p,ok=True):
        for secret in ["fixture-access-a","fixture-access-b","fixture-refresh-a","fixture-refresh-b","fixture-new-access-b","fixture-new-refresh-b","fixture-new-access-a","fixture-new-refresh-a","fixture-custom-api-key","fixture-anthropic-api-key","ENV-NEVER-SEND"]:
            self.assertNotIn(secret,p.stdout+p.stderr)
        self.assertEqual(p.returncode==0,ok,p.stderr)
        return json.loads(p.stdout)
    def init(self,expired=False):
        data=state(expired);out=self.run_cmd(["auth-lab-init",str(self.lab)],data)
        self.assertEqual(out,{"active":"alice","ready_accounts":["alice","bob"],"available_keys":["FIXTURE_CUSTOM_KEY","ANTHROPIC_API_KEY"]})
        return data
    def read(self):return json.loads((self.lab/"auth.json").read_text())
    def spec(self,provider,oauth,account="bob",force=False,config=None,origin=ORIGIN,body=None):
        return {"config":config or {"provider":"openai-responses","api_base":OFFICIAL,"auth":"chatgpt","chatgpt_account":account},
                "approved_origin":origin,"provider_base":provider.origin+"/v1","provider_origin":provider.origin,
                "refresh_base":oauth.origin,"refresh_origin":oauth.origin,"ca_pem":self.ca,"force":force,
                "body":body or {"model":"offline-fixture","stream":True,"input":[{"role":"user","content":"fixture"}],"prompt_cache_key":UUID},"session_id":UUID}
    def call(self,spec,ok=True,cancel=0):return self.run_cmd(["auth-lab-call",str(self.lab),"2000","7000",str(cancel)],spec,ok)

    def test_cached_accounts_are_independent_and_key_never_printed(self):
        self.init();p=self.provider();o=self.oauth()
        a=self.call(self.spec(p,o,"alice"));b=self.call(self.spec(p,o,"bob"))
        self.assertEqual((a["route"]["account"],b["route"]["account"]),("alice","bob"))
        self.assertFalse(a["refreshed"] or b["refreshed"]);self.assertFalse(o.requests)
        self.assertEqual([x[1]["authorization"] for x in p.requests],["Bearer fixture-access-a","Bearer fixture-access-b"])
        self.assertEqual(self.read()["active"],"alice")

    def test_pinned_saved_connection_routes_actual_tls_request(self):
        self.init(); p=self.provider(); o=self.oauth()
        spec=self.spec(p,o)
        spec["settings"]={
            "provider":"openai-responses","auth":"chatgpt","chatgpt_account":"alice",
            "model":"offline-fixture","active_connection":"alice-profile",
            "connections":{
                "alice-profile":{"name":"Alice","config":{}},
                "bob-profile":{"name":"Bob","config":{
                    "provider":"openai-responses","auth":"chatgpt",
                    "chatgpt_account":"bob","model":"offline-fixture"}}}}
        spec["selection"]={"connection_id":"bob-profile"}
        actual=self.call(spec)
        self.assertEqual(actual["route"]["account"],"bob")
        self.assertEqual(p.requests[0][1]["authorization"],"Bearer fixture-access-b")
        self.assertEqual(self.read()["active"],"alice")
        self.assertEqual(p.requests[0][2]["reasoning"]["effort"],"high")
        for field,value in (("reasoning",{"effort":"low"}),("service_tier","priority"),
                            ("max_output_tokens",1000)):
            spec["body"][field]=value
            self.call(spec,ok=False)
            del spec["body"][field]
        spec["selection"]["model"]="a-different-model"
        self.call(spec,ok=False)
        self.assertEqual(len(p.requests),1)
        self.assertFalse(o.requests)

    def test_saved_original_config_refresh_pins_selected_profile(self):
        before=self.init(True);p=self.provider();o=self.oauth()
        config={"provider":"openai-responses","auth":"chatgpt","chatgpt_account":"alice",
                "model":"offline-fixture","active_connection":"a",
                "connections":{"a":{"name":"Alice","config":{}},
                               "b":{"name":"Bob","config":{"provider":"openai-responses",
                                      "auth":"chatgpt","chatgpt_account":"bob","model":"offline-fixture"}}}}
        cfg=self.lab/"config.json"
        cfg.write_text(json.dumps(config));cfg.chmod(0o600)
        spec=self.spec(p,o);del spec["config"]
        spec.update(saved_config=True,selection={"connection_id":"b"})
        out=self.call(spec)
        self.assertEqual(out["route"]["account"],"bob")
        self.assertTrue(out["refreshed"])
        self.assertEqual(o.requests[0][2]["refresh_token"],"fixture-refresh-b")
        self.assertEqual(p.requests[0][1]["authorization"],"Bearer fixture-new-access-b")
        self.assertEqual(self.read()["accounts"]["alice"],before["accounts"]["alice"])
        self.assertEqual(self.read()["active"],"alice")
        self.assertEqual(json.loads(cfg.read_text()),config)
        # Mixed inline/saved routing is rejected before accessing either peer.
        spec["config"]={"auth":"chatgpt","chatgpt_account":"alice"}
        self.call(spec,ok=False)
        self.assertEqual(len(o.requests),1);self.assertEqual(len(p.requests),1)

    def test_expired_account_rotates_only_selected_record(self):
        before=self.init(True);p=self.provider();o=self.oauth()
        out=self.call(self.spec(p,o))
        self.assertTrue(out["refreshed"]);self.assertEqual(out["route"]["account"],"bob")
        self.assertEqual(o.requests[0][0],"/api/accounts/oauth/token")
        self.assertEqual(o.requests[0][2],{"grant_type":"refresh_token","client_id":"fixture-client-b","refresh_token":"fixture-refresh-b","resource":OFFICIAL})
        self.assertNotIn("authorization",o.requests[0][1]);self.assertEqual(o.requests[0][1]["content-type"],"application/x-www-form-urlencoded")
        self.assertEqual(p.requests[0][1]["authorization"],"Bearer fixture-new-access-b")
        actual=self.read();self.assertEqual(actual["accounts"]["alice"],before["accounts"]["alice"]);self.assertEqual(actual["active"],"alice")
        self.assertEqual(actual["accounts"]["bob"]["refresh_token"],"fixture-new-refresh-b");self.assertGreater(actual["accounts"]["bob"]["expires_at"],time.time()+3500)
        if os.name=="posix":self.assertEqual((self.lab/"auth.json").stat().st_mode&0o777,0o600)

    def test_concurrent_force_refresh_uses_rotated_token_once(self):
        self.init(True);p=self.provider();entered=threading.Event();release=threading.Event()
        def respond(h):
            entered.set();release.wait(4)
            send(h,json.dumps(rotated()).encode(),ctype="application/json")
        o=self.server(respond)
        args=[BIN,"auth-lab-call",str(self.lab),"4000","10000","0"]
        spec=json.dumps(self.spec(p,o,force=True))
        def start():
            proc=subprocess.Popen(args,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=self.env,cwd=self.home)
            proc.stdin.write(spec);proc.stdin.close();proc.stdin=None
            return proc
        one=start()
        try:
            self.assertTrue(entered.wait(3))
            two=start()
            try:
                time.sleep(.5);self.assertIsNone(two.poll())
                release.set()
                outs=[]
                for proc in (one,two):
                    stdout,stderr=proc.communicate(timeout=10)
                    outs.append(self.check(subprocess.CompletedProcess(args,proc.returncode,stdout,stderr)))
                self.assertEqual(sum(out["refreshed"] for out in outs),1)
                self.assertEqual(len(o.requests),1)
                self.assertEqual([r[1]["authorization"] for r in p.requests],["Bearer fixture-new-access-b"]*2)
            finally:
                if two.poll() is None:two.kill();two.wait()
        finally:
            release.set()
            if one.poll() is None:one.kill();one.wait()

    def test_default_active_change_during_lock_does_not_change_pinned_account(self):
        data=state(True)
        data["accounts"]["alice"]["expires_at"]=time.time()-10
        self.run_cmd(["auth-lab-init",str(self.lab)],data)
        p=self.provider();o=self.oauth({"access_token":"fixture-new-access-a","refresh_token":"fixture-new-refresh-a","expires_in":3600,"scope":SCOPE})
        cfg={"provider":"openai-responses","auth":"chatgpt","api_base":OFFICIAL}
        spec=json.dumps(self.spec(p,o,config=cfg))
        lock=self.lab/"auth.lock"
        with lock.open("a+") as f:
            fcntl.flock(f,fcntl.LOCK_EX)
            proc=subprocess.Popen([BIN,"auth-lab-call",str(self.lab),"4000","7000","0"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=self.env,cwd=self.home)
            proc.stdin.write(spec);proc.stdin.close();proc.stdin=None
            try:
                time.sleep(.5)
                self.assertIsNone(proc.poll())
                data["active"]="bob"
                auth.Store(self.lab).save(data)
                fcntl.flock(f,fcntl.LOCK_UN)
                stdout,stderr=proc.communicate(timeout=10)
                got=self.check(subprocess.CompletedProcess([],proc.returncode,stdout,stderr))
                self.assertEqual(got["route"]["account"],"alice")
                self.assertEqual(o.requests[0][2]["client_id"],"fixture-client-a")
                self.assertEqual(p.requests[0][1]["authorization"],"Bearer fixture-new-access-a")
                self.assertEqual(self.read()["active"],"bob")
            finally:
                if proc.poll() is None:proc.kill();proc.wait()

    def test_cancel_during_refresh_does_not_send_model_call(self):
        before=self.init(True);p=self.provider()
        def slow(h):
            time.sleep(1)
            send(h,json.dumps(rotated()).encode(),ctype="application/json")
        o=self.server(slow)
        got=self.call(self.spec(p,o),ok=False,cancel=100)
        self.assertEqual(got["kind"],"Cancelled");self.assertFalse(p.requests)
        self.assertEqual(self.read(),before)

    def test_terminal_error_clears_one_account_no_fallback(self):
        before=self.init(True);p=self.provider();o=self.oauth({"error":{"code":"","type":"invalid_grant"}},400)
        out=self.call(self.spec(p,o),ok=False)
        self.assertEqual((out["kind"],out["code"]),("NeedLogin","invalid_grant"))
        self.assertFalse(p.requests)
        after=self.read()
        self.assertEqual(after["accounts"]["alice"],before["accounts"]["alice"])
        self.assertNotIn("refresh_token",after["accounts"]["bob"])
        self.assertNotIn("access_token",after["accounts"]["bob"])
        self.assertEqual(after["active"],"alice")
        self.assertEqual(self.call(self.spec(p,o),ok=False)["kind"],"NeedLogin")
        self.assertEqual(len(o.requests),1)

    def test_temporary_and_malformed_refresh_preserve_state(self):
        before=self.init(True);p=self.provider()
        for o in [self.oauth({"error":"server_error"},503),self.oauth({"access_token":"fixture-new-access-b","expires_in":3600}),self.oauth({**rotated(),"id_token":"not-synthetic"})]:
            if len(o.requests):self.fail("unexpected prior refresh")
            out=self.call(self.spec(p,o),ok=False)
            self.assertEqual(out["kind"],"AuthError");self.assertEqual(self.read(),before)
        self.assertFalse(p.requests)

    def test_scope_withdrawal_persists_rotation_but_never_calls_provider(self):
        self.init(True);p=self.provider();o=self.oauth(rotated("openid profile"))
        out=self.call(self.spec(p,o),ok=False)
        self.assertEqual(out["kind"],"NeedLogin");self.assertFalse(p.requests)
        self.assertEqual(self.read()["accounts"]["bob"]["refresh_token"],"fixture-new-refresh-b")
        self.assertIs(self.read()["accounts"]["bob"]["plan_usage"],False)

    def test_native_route_rejects_nonofficial_chatgpt_even_legacy(self):
        availability={"active":"alice","ready_accounts":["alice","bob"],"available_keys":["FIXTURE_CUSTOM_KEY","OPENAI_API_KEY"]}
        for cfg,origin in [
            ({"provider":"openai-responses","auth":"chatgpt","api_base":"https://gateway.example/v1"},"https://gateway.example"),
            ({"provider":"openai-responses","auth":"auto","chatgpt_account":"bob"},ORIGIN),
            ({"provider":"openai-responses","auth":"chatgpt","chatgpt_account":"missing"},ORIGIN),
            ({"provider":"openai-responses","auth":"chatgpt","gateway":True},ORIGIN),
            ({"provider":"anthropic","auth":"google"},"https://api.anthropic.com"),
        ]:
            out=self.run_cmd(["inspect-auth-route"],{"config":cfg,"availability":availability,"approved_origin":origin},ok=False)
            self.assertIn(out["kind"],("Configuration","NeedLogin"))
        cfg={"provider":"openai-responses","auth":"auto","api_base":"https://gateway.example/v1","api_key_env":"FIXTURE_CUSTOM_KEY"}
        got=self.run_cmd(["inspect-auth-route"],{"config":cfg,"availability":availability,"approved_origin":"https://gateway.example"})
        self.assertEqual(got["kind"],"api_key");self.assertEqual(got["key_name"],"FIXTURE_CUSTOM_KEY")
        cfg.pop("api_key_env")
        got=self.run_cmd(["inspect-auth-route"],{"config":cfg,"availability":availability,"approved_origin":"https://gateway.example"})
        self.assertEqual(got["kind"],"none");self.assertIsNone(got["key_name"])

    def test_saved_api_key_only_sent_to_matching_provider(self):
        self.init();o=self.oauth()
        raw={"model":"offline-fixture","content":[{"type":"text","text":"answer"}],"stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":1}}
        p=self.server(lambda h:send(h,json.dumps(raw).encode(),ctype="application/json"))
        cfg={"provider":"anthropic","auth":"api_key","api_base":"https://api.anthropic.com"}
        body={"model":"offline-fixture","stream":False,"messages":[{"role":"user","content":"test"}]}
        out=self.call(self.spec(p,o,config=cfg,origin="https://api.anthropic.com",body=body))
        self.assertEqual(out["route"]["kind"],"api_key");self.assertFalse(o.requests)
        self.assertEqual(p.requests[0][1]["x-api-key"],"fixture-anthropic-api-key");self.assertNotIn("authorization",p.requests[0][1])

    def test_refuse_existing_directory_and_auth_symlink(self):
        unknown=self.root/"unknown";unknown.mkdir(mode=0o700);marker=unknown/"unrelated";marker.write_text("keep")
        out=self.run_cmd(["auth-lab-init",str(unknown)],state(),ok=False)
        self.assertEqual(out["kind"],"Configuration");self.assertEqual(marker.read_text(),"keep")
        self.init();outside=self.root/"outside.json";outside.write_text("not auth")
        (self.lab/"auth.json").unlink();(self.lab/"auth.json").symlink_to(outside)
        p=self.provider();o=self.oauth()
        out=self.call(self.spec(p,o),ok=False)
        self.assertEqual(out["kind"],"Configuration");self.assertEqual(outside.read_text(),"not auth")
        self.assertFalse(o.requests or p.requests)

    def test_refuse_auth_hardlink_without_opening_record(self):
        self.init();outside=self.root/"outside.json";outside.write_text("unrelated fixture data");outside.chmod(0o600)
        (self.lab/"auth.json").unlink();os.link(outside,self.lab/"auth.json")
        p=self.provider();o=self.oauth()
        out=self.call(self.spec(p,o),ok=False)
        self.assertEqual(out["kind"],"Configuration");self.assertEqual(outside.read_text(),"unrelated fixture data")
        self.assertFalse(o.requests or p.requests)

    def test_concurrent_initialization_never_overwrites_store(self):
        a=state();b=state();b["active"]="bob"
        args=[BIN,"auth-lab-init",str(self.lab)]
        def run(data):
            return subprocess.run(args,input=json.dumps(data),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=5)
        from concurrent.futures import ThreadPoolExecutor
        with ThreadPoolExecutor(max_workers=2) as pool:
            outcomes=list(pool.map(run,[a,b]))
        self.assertEqual(sum(p.returncode==0 for p in outcomes),1)
        self.assertEqual(self.read()["active"],"alice" if outcomes[0].returncode==0 else "bob")
        for p in outcomes:
            self.assertNotIn("fixture-access-a",p.stdout+p.stderr)
            self.assertNotIn("fixture-refresh-b",p.stdout+p.stderr)

    def test_original_https_refresh_form_and_rotation_match(self):
        before=self.init(True);p=self.provider();o=self.oauth()
        self.call(self.spec(p,o))
        native=self.read()
        with tempfile.TemporaryDirectory() as d, patch.dict(os.environ,{"FREEHAND_AUTH_BASE":o.origin,"SSL_CERT_FILE":str(self.certs/"root.pem"),"NO_PROXY":"127.0.0.1,localhost","no_proxy":"127.0.0.1,localhost"}):
            store=auth.Store(Path(d),account="bob");store.save(copy.deepcopy(before))
            self.assertEqual(store.access_token(force_refresh=True),"fixture-new-access-b")
            original=store.load()
        self.assertEqual(len(o.requests),2)
        self.assertEqual(o.requests[0][0],o.requests[1][0]);self.assertEqual(o.requests[0][2],o.requests[1][2])
        self.assertEqual(o.requests[0][1]["content-type"],o.requests[1][1]["content-type"])
        self.assertEqual(o.requests[0][1]["user-agent"],o.requests[1][1]["user-agent"])
        self.assertEqual(native["accounts"]["alice"],original["accounts"]["alice"])
        a=native["accounts"]["bob"];b=original["accounts"]["bob"]
        self.assertLess(abs(a.pop("expires_at")-b.pop("expires_at")),3)
        a.pop("saved_at");b.pop("saved_at");self.assertEqual(a,b)

    def test_refresh_redirect_refused_and_no_second_origin(self):
        before=self.init(True);p=self.provider();target=self.oauth()
        o=self.server(lambda h:send(h,b"redirect",status=307,headers={"Location":target.origin+"/api/accounts/oauth/token"}))
        out=self.call(self.spec(p,o),ok=False)
        self.assertEqual(out["kind"],"AuthError");self.assertFalse(target.requests or p.requests)
        self.assertEqual(self.read(),before)

if __name__=="__main__":unittest.main()
