"""Real local TLS authorization code + loopback callback; no browser or provider accounts."""
import base64
import hashlib
import json
import os
import socket
import subprocess
import threading
import time
import unittest
from urllib.parse import parse_qs, urlencode, urlsplit
from urllib.request import Request, build_opener, ProxyHandler
from urllib.error import HTTPError

import auth_contract as authlab
from auth_contract import BIN, OFFICIAL, SCOPE, state, rotated
from tls_contract import send
from freehand.runtime import auth as reference

def b64(data):return base64.urlsafe_b64encode(data).decode("ascii").rstrip("=")

class OAuthContract(authlab.AccountContract):
    def begin(self,peer,**opts):
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"port":0,**opts}
        p=subprocess.Popen([BIN,"auth-lab-login",str(self.lab),"5000","0"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,env=self.env,cwd=self.home)
        self.addCleanup(lambda: p.kill() if p.poll() is None else None)
        p.stdin.write(json.dumps(spec));p.stdin.close();p.stdin=None
        line=p.stdout.readline()
        info=json.loads(line)
        self.assertIn("authorization_url",info,line)
        q={k:v[0] for k,v in parse_qs(urlsplit(info["authorization_url"]).query).items()}
        self.assertEqual(urlsplit(info["authorization_url"]).path,"/api/accounts/authorize")
        self.assertEqual(q["resource"],OFFICIAL);self.assertEqual(q["code_challenge_method"],"S256")
        self.assertEqual(q["scope"],reference.SCOPE)
        self.assertEqual(q["response_type"],"code")
        self.assertEqual(len(q["nonce"]),43);self.assertEqual(len(q["state"]),43)
        self.assertNotEqual(q["nonce"],q["state"])
        self.assertEqual(urlsplit(q["redirect_uri"]).hostname,"127.0.0.1")
        return p,q
    def callback(self,q,params=None,path=None,host=None):
        full={"state":q["state"],"code":"fixture-code","client_id":"fixture-client-new"}
        if params is not None:full=params
        req=Request((path or q["redirect_uri"])+"?"+urlencode(full,doseq=True))
        if host:req.add_header("Host",host)
        op=build_opener(ProxyHandler({}))
        try:
            with op.open(req,timeout=2) as res:
                self.assertEqual(res.headers.get("Cache-Control"),"no-store")
                self.assertNotIn("fixture-code",res.read().decode())
                return res.status
        except HTTPError as e:return e.code
    def finish(self,p,ok=True):
        out,err=p.communicate(timeout=8)
        self.assertEqual(p.returncode==0,ok,(out,err))
        self.assertNotIn("fixture-new-access-b",out+err)
        self.assertNotIn("fixture-new-refresh-b",out+err)
        self.assertNotIn("fixture-code",out+err)
        return json.loads(out)
    def peer(self,subject="carol",**claim_override):
        context={}
        def respond(h):
            if h.path=="/.well-known/openid-configuration":
                send(h,json.dumps({"revocation_endpoint":context["peer"].origin+"/api/revoke"}).encode(),ctype="application/json")
                return
            if h.path=="/api/revoke":
                send(h,b"",ctype="application/json");return
            q=context["q"]
            claims={"iss":context["peer"].origin,"sub":subject,"aud":context.get("client","fixture-client-new"),"nonce":q["nonce"],"exp":time.time()+1200,"email":subject+"@example.invalid",**claim_override}
            token=rotated()
            token["id_token"]="fixture-header."+b64(json.dumps(claims).encode())+".signature"
            send(h,json.dumps(token).encode(),ctype="application/json")
        peer=self.server(respond);context["peer"]=peer
        return peer,context
    def login_new(self,peer,c,**opts):
        p,q=self.begin(peer,new_account=True,**opts);c["q"]=q
        self.assertEqual(q["client_id"],reference.DYNAMIC_CLIENT_ID)
        self.assertEqual(q["agent_name_hint"],reference.AGENT_NAME)
        self.assertNotIn("login_hint",q)
        self.assertEqual(self.callback(q),200)
        return p,q
    def test_oauth_registration_pkce_host_and_metadata(self):
        before=self.init();peer,c=self.peer()
        p,q=self.login_new(peer,c,keep_active=True)
        out=self.finish(p);self.assertEqual(out,{"account":"carol","first":True,"ready":True,"active":"alice"})
        form=peer.requests[0][2];verifier=form["code_verifier"]
        self.assertEqual(reference.b64url(hashlib.sha256(verifier.encode()).digest()),q["code_challenge"])
        self.assertEqual(form,{"grant_type":"authorization_code","client_id":"fixture-client-new","code":"fixture-code","code_verifier":verifier,"redirect_uri":q["redirect_uri"],"resource":OFFICIAL})
        self.assertNotIn("authorization",peer.requests[0][1])
        actual=self.read();self.assertEqual(actual["accounts"]["alice"],before["accounts"]["alice"]);self.assertEqual(actual["accounts"]["bob"],before["accounts"]["bob"])
        self.assertEqual(actual["accounts"]["carol"]["ext_agent_host_id"],q["ext_agent_host_id"])
        self.assertEqual((self.lab/"host_id").read_text().strip(),q["ext_agent_host_id"])
        self.assertEqual((self.lab/"host_id").stat().st_mode&0o777,0o600)
        self.assertEqual(actual["api_keys"],before["api_keys"])
    def test_oauth_wrong_state_duplicate_and_host_not_consumed(self):
        self.init();peer,c=self.peer();p,q=self.begin(peer,new_account=True);c["q"]=q
        self.assertEqual(self.callback(q,{"state":"wrong","code":"fixture-code"}),400)
        self.assertEqual(self.callback(q,{"state":[q["state"],q["state"]],"code":"fixture-code"}),400)
        self.assertEqual(self.callback(q,host="evil.invalid"),400)
        self.assertEqual(self.callback(q,path=q["redirect_uri"].replace("/auth/callback","/wrong")),404)
        self.assertEqual(self.callback(q),200);self.finish(p);self.assertEqual(len(peer.requests),1)
    def test_oauth_reauth_pinned_subject_and_host_id(self):
        before=self.init();peer,c=self.peer("bob");p,q=self.begin(peer,subject="bob",keep_active=True)
        c["q"]=q;c["client"]="fixture-client-b"
        self.assertEqual(q["client_id"],"fixture-client-b");self.assertEqual(q["login_hint"],"bob@example.invalid");self.assertNotIn("agent_name_hint",q)
        self.assertEqual(self.callback(q,{"state":q["state"],"code":"fixture-code"}),200)
        self.assertEqual(self.finish(p)["first"],False)
        self.assertEqual(self.read()["accounts"]["alice"],before["accounts"]["alice"])
        p2,q2=self.begin(peer,subject="bob",keep_active=True);c["q"]=q2
        self.assertEqual(q2["ext_agent_host_id"],q["ext_agent_host_id"])
        self.assertNotEqual(q2["state"],q["state"])
        self.assertEqual(self.callback(q2,{"state":q2["state"],"code":"fixture-code","client_id":"fixture-wrong"}),200)
        self.finish(p2,False);self.assertEqual(len(peer.requests),1)
    def test_oauth_nonce_issuer_audience_expiry_rejected(self):
        before=self.init()
        for claims in [{"nonce":"wrong"},{"iss":"https://different.invalid"},{"aud":"fixture-wrong"},{"exp":time.time()-120},{"sub":""},{"aud":["fixture-client-new","other"],"azp":"other"}]:
            with self.subTest(claims=claims):
                peer,c=self.peer(**claims);p,_=self.login_new(peer,c);self.finish(p,False);self.assertEqual(self.read(),before)
    def test_oauth_wrong_account_reauth_does_not_replace(self):
        before=self.init();peer,c=self.peer("carol");p,q=self.begin(peer,subject="bob");c["q"]=q;c["client"]="fixture-client-b"
        self.assertEqual(self.callback(q,{"state":q["state"],"code":"fixture-code"}),200);self.finish(p,False);self.assertEqual(self.read(),before)
    def test_oauth_concurrent_update_does_not_replace(self):
        before=self.init();peer,c=self.peer("bob");p,q=self.begin(peer,subject="bob");c["q"]=q;c["client"]="fixture-client-b"
        before["accounts"]["bob"]["refresh_token"]="fixture-concurrent-token"
        (self.lab/"auth.json").write_text(json.dumps(before))
        self.assertEqual(self.callback(q,{"state":q["state"],"code":"fixture-code"}),200);self.finish(p,False);self.assertEqual(self.read(),before);self.assertFalse(peer.requests)
    def test_oauth_denied_no_exchange(self):
        before=self.init();peer,c=self.peer();p,q=self.begin(peer,new_account=True);c["q"]=q
        self.assertEqual(self.callback(q,{"state":q["state"],"error":"access_denied"}),400);self.finish(p,False)
        self.assertEqual(self.read(),before);self.assertFalse(peer.requests)
    def test_oauth_missing_registration_no_exchange(self):
        before=self.init();peer,c=self.peer();p,q=self.begin(peer,new_account=True);c["q"]=q
        self.assertEqual(self.callback(q,{"state":q["state"],"code":"fixture-code"}),200);self.finish(p,False)
        self.assertEqual(self.read(),before);self.assertFalse(peer.requests)
    def test_oauth_callback_fallback_port(self):
        self.init();peer,c=self.peer()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0));sock.listen()
            p,q=self.begin(peer,new_account=True,port=sock.getsockname()[1]);c["q"]=q
            self.assertNotEqual(urlsplit(q["redirect_uri"]).port,sock.getsockname()[1])
            self.assertEqual(self.callback(q),200);self.finish(p)
    def test_oauth_revocation_only_selected(self):
        before=self.init();peer,c=self.peer()
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"subject":"bob"}
        out=self.run_cmd(["auth-lab-revoke",str(self.lab),"3000","0"],spec)
        self.assertEqual(out,{"account":"bob","revoked":True,"cleared":True})
        self.assertEqual(peer.requests[1][2],{"token":"fixture-refresh-b","client_id":"fixture-client-b","token_type_hint":"refresh_token"})
        actual=self.read();self.assertEqual(actual["accounts"]["alice"],before["accounts"]["alice"]);self.assertEqual(actual["active"],"alice")
        self.assertEqual(actual["accounts"]["bob"]["client_id"],"fixture-client-b")
        self.assertNotIn("refresh_token",actual["accounts"]["bob"])
    def test_oauth_cross_origin_revoke_never_sends_token(self):
        before=self.init();other,c=self.peer()
        peer=self.server(lambda h:send(h,json.dumps({"revocation_endpoint":other.origin+"/api/revoke"}).encode(),ctype="application/json"))
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"subject":"bob"}
        out=self.run_cmd(["auth-lab-revoke",str(self.lab),"3000","0"],spec)
        self.assertFalse(out["revoked"]);self.assertTrue(out["cleared"]);self.assertFalse(other.requests)
        self.assertEqual(self.read()["accounts"]["alice"],before["accounts"]["alice"])
    def test_oauth_exchange_redirect_never_forwarded(self):
        before=self.init();other,c=self.peer()
        peer=self.server(lambda h:send(h,b"",302,ctype="application/json",headers={"Location":other.origin+"/token"}))
        p,q=self.begin(peer,new_account=True)
        self.assertEqual(self.callback(q),200);self.finish(p,False)
        self.assertFalse(other.requests);self.assertEqual(self.read(),before)

    def test_oauth_duplicate_registration_does_not_replace(self):
        before=self.init();peer,c=self.peer("alice")
        p,_=self.login_new(peer,c);self.finish(p,False)
        self.assertEqual(self.read(),before)

    def test_oauth_revocation_unconfirmed_is_reported(self):
        before=self.init()
        peer=self.server(lambda h:send(h,b"{}",status=503,ctype="application/json"))
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"subject":"bob"}
        out=self.run_cmd(["auth-lab-revoke",str(self.lab),"3000","0"],spec)
        self.assertEqual(out,{"account":"bob","revoked":False,"cleared":True})
        self.assertEqual(self.read()["accounts"]["alice"],before["accounts"]["alice"])
        self.assertNotIn("refresh_token",self.read()["accounts"]["bob"])
    def test_oauth_cancelled_callback_leaves_accounts_unchanged(self):
        before=self.init();peer,c=self.peer()
        spec={"base":peer.origin,"origin":peer.origin,"ca_pem":self.ca,"new_account":True,"port":0}
        p=subprocess.run([BIN,"auth-lab-login",str(self.lab),"4000","100"],input=json.dumps(spec),text=True,capture_output=True,env=self.env,cwd=self.home,timeout=5)
        self.assertNotEqual(p.returncode,0);self.assertEqual(json.loads(p.stdout.splitlines()[-1])["kind"],"Cancelled")
        self.assertFalse(peer.requests);self.assertEqual(self.read(),before)

if __name__=="__main__":
    names=[n for n in dir(OAuthContract) if n.startswith("test_oauth_")]
    result=unittest.TextTestRunner(verbosity=2).run(unittest.TestSuite(OAuthContract(n) for n in names))
    raise SystemExit(not result.wasSuccessful())
