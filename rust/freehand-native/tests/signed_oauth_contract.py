"""Signed native OAuth lane, independent RSA signer and real loopback TLS.

All identities, codes and tokens are laboratory values, never actual credentials.
"""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import build_opener, ProxyHandler
from urllib.error import HTTPError

from contract import BIN
import tls_contract as tls
from tls_contract import TLSFixture, send

ORIGIN="https://api.openai.com/v1"
CODE="LAB-ONLY-oauth-code"
CLIENT="oaiapp_lab-registration"
TOKEN="LAB-ONLY-access-token"
REFRESH="LAB-ONLY-refresh-token"
SCOPE="chatgpt.tokens.use.direct"


def b64(v):
    return base64.urlsafe_b64encode(v).decode().rstrip("=")


class SignedOAuthContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tls.TLSContract.setUpClass()
        cls.certdir=tls.TLSContract.d
        cls.ca=tls.TLSContract.ca
        cls.keydir=tempfile.TemporaryDirectory()
        cls.key=Path(cls.keydir.name)/"signing.pem"
        subprocess.run(["openssl","genpkey","-algorithm","RSA","-pkeyopt","rsa_keygen_bits:2048",
                        "-out",str(cls.key)],check=True,capture_output=True)
        mod=subprocess.check_output(["openssl","rsa","-in",str(cls.key),"-modulus","-noout"],
                                    stderr=subprocess.DEVNULL).decode().strip().split("=")[1]
        cls.jwk={"kty":"RSA","kid":"lab-key","use":"sig","alg":"RS256",
                 "n":b64(bytes.fromhex(mod)),"e":b64((65537).to_bytes(3,"big"))}

    @classmethod
    def tearDownClass(cls):
        cls.keydir.cleanup()
        tls.TLSContract.tearDownClass()

    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name)
        self.auth=self.root/"auth";self.auth.mkdir(mode=0o700)
        self.home=self.root/"ambient";self.home.mkdir(mode=0o700)
        self.marker=self.auth/".native-signed-oauth-fixture"
        self.marker.write_text("native-signed-oauth-fixture-v1")
        self.marker.chmod(0o600)
        self.env={"HOME":str(self.home),"PATH":"","FREEHAND_HOME":str(self.home),
                  "HTTPS_PROXY":"http://127.0.0.1:1","OPENAI_API_KEY":"LAB-ONLY-ambient"}
        self.servers=[]

    def tearDown(self):
        for peer in reversed(self.servers):peer.close()
        self.assertEqual(list(self.home.iterdir()),[])

    def peer(self,subject="lab-user",mode="ok",claims=None,scope="openid "+SCOPE):
        ctx={}
        def respond(h):
            if h.path=="/.well-known/jwks.json":
                keys=[self.jwk]
                if mode=="wrong-key":keys=[dict(self.jwk,kid="other")]
                if mode=="duplicate-key":keys=[self.jwk,self.jwk]
                send(h,json.dumps({"keys":keys}).encode(),ctype="application/json")
                return
            if h.path=="/.well-known/openid-configuration":
                send(h,json.dumps({"issuer":ctx["peer"].origin,"revocation_endpoint":ctx["peer"].origin+"/api/revoke"}).encode(),
                     ctype="application/json")
                return
            if h.path=="/api/revoke":
                send(h,b"",ctype="application/json");return
            if h.path!="/api/accounts/oauth/token":
                send(h,b"{}",status=404,ctype="application/json");return
            q=ctx["q"]
            c={"iss":ctx["peer"].origin,"aud":ctx.get("client",CLIENT),"sub":subject,
               "iat":int(time.time()),"exp":int(time.time()+300),"nonce":q["nonce"],
               "email":subject+"@example.invalid","at_hash":b64(hashlib.sha256(TOKEN.encode()).digest()[:16])}
            c.update(claims or {})
            header={"alg":"RS256","kid":"lab-key"}
            if mode=="none":header["alg"]="none"
            if mode=="injected-jku":header["jku"]="https://example.invalid/jwks"
            raw=(b64(json.dumps(header).encode())+"."+b64(json.dumps(c).encode())).encode()
            sig=subprocess.run(["openssl","dgst","-sha256","-sign",str(self.key)],input=raw,
                              capture_output=True,check=True).stdout
            if mode=="bad-signature":sig=bytes([sig[0]^1])+sig[1:]
            token={"access_token":TOKEN,"refresh_token":REFRESH,"expires_in":3600,
                   "token_type":"Bearer","id_token":raw.decode()+"."+b64(sig)}
            if scope is not None:token["scope"]=scope
            send(h,json.dumps(token).encode(),ctype="application/json")
        peer=TLSFixture(respond,self.certdir/"server.pem",self.certdir/"server.key")
        self.servers.append(peer);ctx["peer"]=peer
        return peer,ctx

    def begin(self,peer,ctx,**opts):
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"port":0,
              **({"new_account":True} if not opts else opts)}
        p=subprocess.Popen([BIN,"auth-signed-fixture-login",str(self.auth),"5000","0"],
                           stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,
                           text=True,env=self.env,cwd=self.home)
        self.addCleanup(lambda:p.kill() if p.poll() is None else None)
        p.stdin.write(json.dumps(spec));p.stdin.close();p.stdin=None
        line=json.loads(p.stdout.readline())
        self.assertIn("authorization_url",line)
        q={k:v[0] for k,v in parse_qs(urlsplit(line["authorization_url"]).query).items()}
        self.assertEqual(urlsplit(line["authorization_url"]).path,"/api/accounts/authorize")
        self.assertEqual(q["resource"],ORIGIN)
        self.assertEqual(q["code_challenge_method"],"S256")
        self.assertEqual(urlsplit(q["redirect_uri"]).hostname,"127.0.0.1")
        ctx["q"]=q
        return p,q

    def callback(self,q,client=CLIENT,code=CODE,state=None):
        params={"state":q["state"] if state is None else state,"code":code}
        if client is not None:params["client_id"]=client
        try:
            with build_opener(ProxyHandler({})).open(q["redirect_uri"]+"?"+urlencode(params),timeout=2) as r:
                self.assertEqual(r.headers["Cache-Control"],"no-store")
                self.assertNotIn(CODE,r.read().decode())
                return r.status
        except HTTPError as e:return e.code

    def finish(self,p,ok=True):
        out,err=p.communicate(timeout=8)
        self.assertEqual(p.returncode==0,ok,(out,err))
        for secret in (TOKEN,REFRESH,CODE,"id_token","LAB-ONLY-ambient"):
            self.assertNotIn(secret,out+err)
        return json.loads(out)

    def read(self):
        return json.loads((self.auth/"auth.json").read_text())

    def login(self,peer,ctx,**opts):
        p,q=self.begin(peer,ctx,**opts)
        self.assertEqual(self.callback(q),200)
        return p,q

    def active(self):
        peer,ctx=self.peer()
        p,q=self.login(peer,ctx)
        result=self.finish(p)
        self.assertEqual(result,{"account":"lab-user","first":True,"ready":True,"active":"lab-user"})
        return peer,q

    def test_first_registration_signed_jwks_and_pkce(self):
        peer,q=self.active()
        self.assertEqual(q["client_id"],"dynamic_agent_client")
        self.assertEqual(q["agent_name_hint"],"Freehand")
        self.assertEqual([r[0] for r in peer.requests],
                         ["/api/accounts/oauth/token","/.well-known/jwks.json"])
        form=peer.requests[0][2]
        self.assertEqual(b64(hashlib.sha256(form["code_verifier"].encode()).digest()),q["code_challenge"])
        self.assertEqual(form["redirect_uri"],q["redirect_uri"])
        self.assertEqual(form["client_id"],CLIENT)
        self.assertEqual(form["resource"],ORIGIN)
        self.assertNotIn("authorization",peer.requests[0][1])
        actual=self.read()["accounts"]["lab-user"]
        self.assertEqual(actual["ext_agent_host_id"],q["ext_agent_host_id"])
        self.assertEqual(actual["client_id"],CLIENT)
        self.assertEqual(actual["access_token"],TOKEN)
        self.assertTrue(actual["plan_usage"])
        self.assertEqual((self.auth/"auth.json").stat().st_mode&0o777,0o600)

    def test_signature_key_algorithm_and_claim_rejections(self):
        for mode,claims in [
            ("bad-signature",{}),("wrong-key",{}),("duplicate-key",{}),("none",{}),
            ("injected-jku",{}),("ok",{"nonce":"wrong"}),("ok",{"aud":"oaiapp_wrong"}),
            ("ok",{"iss":"https://example.invalid"}),("ok",{"exp":1}),
            ("ok",{"iat":int(time.time()+500)}),("ok",{"at_hash":"wrong"}),
            ("ok",{"aud":[CLIENT,"other"],"azp":"wrong"})]:
            with self.subTest(mode=mode,claims=claims):
                peer,ctx=self.peer(mode=mode,claims=claims)
                p,_=self.login(peer,ctx)
                self.finish(p,False)
                self.assertFalse((self.auth/"auth.json").exists())

    def test_reauth_pins_selected_account_and_preserves_host(self):
        _,q=self.active()
        before=self.read()
        peer,ctx=self.peer(subject="wrong-user")
        p,new=self.begin(peer,ctx,subject="lab-user")
        self.assertEqual(new["client_id"],CLIENT)
        self.assertEqual(new["ext_agent_host_id"],q["ext_agent_host_id"])
        self.assertNotIn("id_token_hint",new)
        self.assertNotIn("agent_name_hint",new)
        self.assertEqual(self.callback(new,client=None),200)
        self.finish(p,False);self.assertEqual(self.read(),before)
        peer,ctx=self.peer()
        p,new=self.begin(peer,ctx,subject="lab-user")
        self.assertEqual(self.callback(new,client="oaiapp_other"),200)
        self.finish(p,False);self.assertEqual(peer.requests,[])

    def test_omitted_scope_never_inherits_prior_plan(self):
        self.active()
        peer,ctx=self.peer(scope=None)
        p,q=self.begin(peer,ctx,subject="lab-user")
        self.assertEqual(self.callback(q,client=None),200)
        self.assertFalse(self.finish(p)["ready"])
        self.assertFalse(self.read()["accounts"]["lab-user"]["plan_usage"])

    def test_same_subject_registration_refuses_overwrite(self):
        self.active()
        before=self.read()
        peer,ctx=self.peer()
        ctx["client"]="oaiapp_second-registration"
        p,q=self.begin(peer,ctx,new_account=True)
        self.assertEqual(self.callback(q,client=ctx["client"]),200)
        self.finish(p,False);self.assertEqual(self.read(),before)

    def test_revoke_exact_selection_and_no_other_record_change(self):
        self.active()
        data=self.read()
        data["accounts"]["other"]={"client_id":"oaiapp_other","refresh_token":"LAB-ONLY-other"}
        (self.auth/"auth.json").write_text(json.dumps(data))
        peer,_=self.peer()
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"subject":"lab-user"}
        out=subprocess.run([BIN,"auth-signed-fixture-revoke",str(self.auth),"3000","0"],
                           input=json.dumps(spec),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=6)
        self.assertEqual(out.returncode,0,out.stderr)
        self.assertEqual(json.loads(out.stdout),{"account":"lab-user","revoked":True,"cleared":True})
        self.assertEqual(peer.requests[1][2]["token"],REFRESH)
        self.assertEqual(self.read()["accounts"]["other"],data["accounts"]["other"])
        self.assertNotIn("refresh_token",self.read()["accounts"]["lab-user"])

    def test_signed_fixture_refuses_nonlaboratory_record_before_revoke(self):
        data={"active":"a","accounts":{"a":{"client_id":"oaiapp_lab","refresh_token":"NOT-A-LAB-TOKEN"}}}
        path=self.auth/"auth.json";path.write_text(json.dumps(data));path.chmod(0o600)
        peer,_=self.peer()
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"subject":"a"}
        out=subprocess.run([BIN,"auth-signed-fixture-revoke",str(self.auth),"1000","0"],
                           input=json.dumps(spec),text=True,capture_output=True,cwd=self.home,env=self.env,timeout=4)
        self.assertNotEqual(out.returncode,0)
        self.assertEqual(peer.requests,[])
        self.assertEqual(self.read(),data)
        self.assertNotIn("NOT-A-LAB-TOKEN",out.stdout+out.stderr)

    def test_cancel_no_code_exchange_and_live_store_rejects_fixture(self):
        peer,_=self.peer()
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"new_account":True,"port":0}
        p=subprocess.run([BIN,"auth-signed-fixture-login",str(self.auth),"3000","100"],
                         input=json.dumps(spec),text=True,capture_output=True,cwd=self.home,env=self.env,timeout=5)
        self.assertNotEqual(p.returncode,0);self.assertEqual(peer.requests,[])
        self.assertFalse((self.auth/"auth.json").exists())
        # Marker denial occurs before any system browser or network operation.
        p=subprocess.run([BIN,"login-native",str(self.auth),"--operator-approved-oauth","--new-account"],
                         capture_output=True,text=True,env=self.env,cwd=self.home,timeout=3)
        self.assertNotEqual(p.returncode,0);self.assertEqual(peer.requests,[])
        self.assertFalse((self.auth/"auth.json").exists())
        self.marker.unlink()
        p=subprocess.run([BIN,"auth-signed-fixture-login",str(self.auth),"1000","0"],
                         input=json.dumps(spec),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=3)
        self.assertNotEqual(p.returncode,0);self.assertEqual(peer.requests,[])
        self.assertFalse((self.auth/"auth.json").exists())

    def test_select_account_is_explicit_and_metadata_only(self):
        self.marker.unlink()
        data={"active":"a","accounts":{
            "a":{"email":"a@example.invalid","refresh_token":"LAB-ONLY-refresh-a","plan_usage":True},
            "b":{"email":"b@example.invalid","refresh_token":"LAB-ONLY-refresh-b","plan_usage":True}}}
        path=self.auth/"auth.json"
        path.write_text(json.dumps(data));path.chmod(0o600)
        for args,ok in [(["select-native",str(self.auth),"b"],False),
                         (["select-native",str(self.auth),"--operator-approved-oauth","c"],False),
                         (["select-native",str(self.auth),"--operator-approved-oauth","b"],True)]:
            out=subprocess.run([BIN,*args],capture_output=True,text=True,env=self.env,cwd=self.home,timeout=4)
            self.assertEqual(out.returncode==0,ok,out.stderr)
            self.assertNotIn("LAB-ONLY",out.stdout+out.stderr)
            self.assertEqual(self.read()["accounts"],data["accounts"])
            self.assertEqual(self.read()["active"],"b" if ok else "a")

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"), "desktop executable not supplied")
    def test_actual_tauri_account_commands(self):
        bin=os.environ["FREEHAND_TAURI_BIN"]
        env=dict(self.env)
        if os.environ.get("FREEHAND_TAURI_LIBS"):
            env["LD_LIBRARY_PATH"]=os.environ["FREEHAND_TAURI_LIBS"]
        # Marker denial before attempting a browser or network connection.
        result=subprocess.run([bin,"--login-native",str(self.auth),"--operator-approved-oauth","--new-account"],
                              capture_output=True,text=True,cwd=self.home,env=env,timeout=4)
        self.assertNotEqual(result.returncode,0);self.assertFalse((self.auth/"auth.json").exists())
        self.marker.unlink()
        data={"active":"a","accounts":{"a":{"email":"a@example.invalid","refresh_token":"LAB-ONLY-a"},
                                      "b":{"email":"b@example.invalid","refresh_token":"LAB-ONLY-b"}}}
        path=self.auth/"auth.json";path.write_text(json.dumps(data));path.chmod(0o600)
        result=subprocess.run([bin,"--accounts-native",str(self.auth)],capture_output=True,text=True,
                              cwd=self.home,env=env,timeout=4)
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertNotIn("LAB-ONLY",result.stdout)
        self.assertEqual(json.loads(result.stdout)["active"],"a")
        result=subprocess.run([bin,"--select-native",str(self.auth),"--operator-approved-oauth","b"],
                              capture_output=True,text=True,cwd=self.home,env=env,timeout=4)
        self.assertEqual(result.returncode,0,result.stderr)
        self.assertEqual(self.read()["active"],"b")
        self.assertEqual(self.read()["accounts"],data["accounts"])

    def test_metadata_only_list_and_missing_approval(self):
        self.marker.unlink()
        p=subprocess.run([BIN,"accounts-native",str(self.auth)],capture_output=True,text=True,
                         env=self.env,cwd=self.home,timeout=3)
        self.assertEqual(p.returncode,0,p.stderr)
        self.assertEqual(json.loads(p.stdout),{"active":None,"accounts":[]})
        self.assertEqual(list(self.auth.iterdir()),[])
        p=subprocess.run([BIN,"login-native",str(self.auth),"--new-account"],
                         capture_output=True,text=True,env=self.env,cwd=self.home,timeout=3)
        self.assertNotEqual(p.returncode,0)
        self.assertEqual(list(self.auth.iterdir()),[])


if __name__=="__main__":
    unittest.main()
