"""Real TLS socket tests against ephemeral local certificates and synthetic credentials."""
import io
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from types import SimpleNamespace
from unittest.mock import patch
from urllib.parse import parse_qs

from freehand.runtime import providers, agent as runtime
from provider_contract import sse, msg, ready
from chat_contract import chunk
from anthropic_contract import encode, stream
from contract import BIN

SECRET="fixture-bearer-only-in-header-123"
API_KEY="fixture-anthropic-only-in-header-456"
UUID="AABBCCDDEEFF00112233445566778899"


def send(h, body, status=200, ctype="text/event-stream", headers=None, delays=False):
    # Unlike a plain HTTP/1.0 test socket, TLS close without close_notify does
    # not constitute a trusted body delimiter. Frame every known-length reply.
    h.send_response(status)
    h.send_header("Content-Type",ctype)
    h.send_header("Content-Length",str(len(body)))
    for k,v in (headers or {}).items():h.send_header(k,v)
    h.end_headers()
    if delays:
        for i in range(0,len(body),7):h.wfile.write(body[i:i+7]);h.wfile.flush()
    else:h.wfile.write(body);h.wfile.flush()


class TLSFixture:
    def __init__(self, fn, cert, key):
        self.requests=[]
        class Handler(BaseHTTPRequestHandler):
            def log_message(_, *args):pass
            def do_GET(inner):
                self.requests.append((inner.path,{k.lower():v for k,v in inner.headers.items()},None))
                try:fn(inner)
                except (OSError,BrokenPipeError,ConnectionResetError):pass
            def do_POST(inner):
                raw=inner.rfile.read(int(inner.headers["content-length"]))
                if inner.headers.get("content-type","").startswith("application/x-www-form-urlencoded"):
                    body={k:v[0] for k,v in parse_qs(raw.decode("ascii")).items()}
                else:
                    body=json.loads(raw)
                self.requests.append((inner.path,{k.lower():v for k,v in inner.headers.items()},body))
                try:fn(inner)
                except (OSError,BrokenPipeError,ConnectionResetError):pass
        self.server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
        self.server.daemon_threads=True
        ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.minimum_version=ssl.TLSVersion.TLSv1_2
        ctx.load_cert_chain(cert,key)
        self.server.socket=ctx.wrap_socket(self.server.socket,server_side=True)
        self.port=self.server.server_address[1]
        self.origin=f"https://127.0.0.1:{self.port}"
        self.thread=threading.Thread(target=self.server.serve_forever,daemon=True)
        self.thread.start()
    def close(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=2)


class TLSContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.certs=tempfile.TemporaryDirectory(prefix="freehand-tls-root-")
        d=Path(cls.certs.name)
        exe=shutil.which("openssl")
        if not exe:raise RuntimeError("openssl required for TLS fixture")
        def run(*args):
            subprocess.run([exe,*args],cwd=d,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True,timeout=30)
        for name in ("root","wrong"):
            run("req","-x509","-newkey","rsa:2048","-nodes","-days","2","-keyout",name+".key","-out",name+".pem",
                "-subj","/CN=FreeHand ephemeral "+name,"-addext","basicConstraints=critical,CA:TRUE",
                "-addext","keyUsage=critical,keyCertSign,cRLSign")
        for name,san in (("server","IP:127.0.0.1"),("wrong-host","DNS:localhost")):
            run("req","-new","-newkey","rsa:2048","-nodes","-keyout",name+".key","-out",name+".csr","-subj","/CN=FreeHand test")
            (d/(name+".ext")).write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName="+san+"\n")
            run("x509","-req","-in",name+".csr","-CA","root.pem","-CAkey","root.key","-CAcreateserial","-days","2",
                "-out",name+".pem","-extfile",name+".ext")
        cls.ca=(d/"root.pem").read_text()
        cls.other_ca=(d/"wrong.pem").read_text()
        cls.d=d
    @classmethod
    def tearDownClass(cls):cls.certs.cleanup()
    def setUp(self):
        self.home=tempfile.TemporaryDirectory(prefix="native-tls-home-")
        self.fixtures=[]
    def tearDown(self):
        for f in reversed(self.fixtures):f.close()
        self.assertEqual(list(Path(self.home.name).iterdir()),[])
        self.home.cleanup()
    def fixture(self,fn,cert="server"):
        f=TLSFixture(fn,self.d/(cert+".pem"),self.d/(cert+".key"));self.fixtures.append(f);return f
    def run_tls(self,f,protocol="responses",*,body=None,auth="bearer",token=SECRET,ca=None,base=None,origin=None,session=UUID,ok=True,idle=1500,total=5000,cancel=0):
        if body is None:body={"model":"offline-fixture","input":[{"role":"user","content":"test"}],"stream":True,"prompt_cache_key":UUID}
        if base is None:base=f.origin+("/gateway" if protocol=="anthropic" else "/gateway/v1")
        spec={"base":base,"approved_origin":origin or f.origin,"ca_pem":self.ca if ca is None else ca,"auth":auth,
              "token":token,"body":body,"session_id":session}
        env={"PATH":"","HOME":self.home.name,"USERPROFILE":self.home.name,"FREEHAND_HOME":self.home.name,"LANG":"C.UTF-8",
             "HTTP_PROXY":"http://127.0.0.1:1","HTTPS_PROXY":"http://127.0.0.1:1","ALL_PROXY":"http://127.0.0.1:1",
             "NO_PROXY":"","SSLKEYLOGFILE":str(Path(self.home.name)/"forbidden.keys"),"OPENAI_API_KEY":"ENV-NEVER-SEND","ANTHROPIC_API_KEY":"ENV-NEVER-SEND"}
        p=subprocess.run([BIN,"provider-tls-fixture",protocol,str(idle),str(total),str(cancel)],input=json.dumps(spec),text=True,capture_output=True,
                         timeout=8,cwd=self.home.name,env=env)
        if token:
            self.assertNotIn(token,p.stdout);self.assertNotIn(token,p.stderr)
        self.assertNotIn("ENV-NEVER-SEND",p.stdout+p.stderr)
        self.assertEqual(p.returncode==0,ok,p.stderr)
        return json.loads(p.stdout),body

    def test_responses_tls_sse_exact_and_session_affinity(self):
        raw=sse(ready([msg("hola 🦀")]))
        f=self.fixture(lambda h:send(h,raw,delays=True))
        result,body=self.run_tls(f)
        events=[]
        response=providers.read_stream(io.BytesIO(raw),lambda k,d:events.append([k,d]))
        self.assertEqual(result["response"],response)
        self.assertEqual(result["events"],events)
        self.assertEqual(result["digest"],dict(zip(("kept","calls","text"),providers.Responses().digest(response))))
        self.assertEqual(len(f.requests),1)
        path,headers,data=f.requests[0]
        self.assertEqual(path,"/gateway/v1/responses")
        self.assertEqual(headers["authorization"],"Bearer "+SECRET)
        self.assertEqual(headers["session_id"],"aabbccdd-eeff-0011-2233-445566778899")
        self.assertEqual(headers["content-type"],"application/json")
        self.assertNotIn("x-api-key",headers);self.assertNotIn("proxy-authorization",headers)
        self.assertEqual(data,body)

    def test_original_python_https_transport_headers_and_payload(self):
        raw=sse(ready([msg("original vs native")]))
        f=self.fixture(lambda h:send(h,raw,delays=True))
        native,body=self.run_tls(f)
        # The same observed server, the original Python HTTPS opener, the same
        # ephemeral CA, and caller-known synthetic header values. No real auth.
        with tempfile.TemporaryDirectory() as d, patch.dict(os.environ,{"SSL_CERT_FILE":str(self.d/"root.pem"),"NO_PROXY":"127.0.0.1,localhost","no_proxy":"127.0.0.1,localhost"}):
            a=runtime.Agent(Path(d)/"session")
            events=[]
            reference=providers._post(a,f.origin+"/gateway/v1/responses",{"Content-Type":"application/json","Authorization":"Bearer "+SECRET,"session_id":"aabbccdd-eeff-0011-2233-445566778899"},body,
                                      lambda resp:providers.read_stream(resp,lambda k,v:events.append([k,v])))
        self.assertEqual(native["response"],reference)
        self.assertEqual(native["events"],events)
        self.assertEqual(len(f.requests),2)
        first,second=f.requests
        self.assertEqual(first[0],second[0]);self.assertEqual(first[2],second[2])
        for key in ("authorization","session_id","content-type","user-agent"):
            self.assertEqual(first[1][key],second[1][key])

    def test_chat_tls_sse_parity(self):
        raw=sse(chunk({"content":"hola 🌄"},finish="stop"))+b"data: [DONE]\n\n"
        f=self.fixture(lambda h:send(h,raw,delays=True))
        body={"model":"offline-fixture","messages":[{"role":"user","content":"test"}],"stream":True}
        result,_=self.run_tls(f,"chat",body=body)
        events=[]
        chat=providers.Chat()
        response=chat.read_stream(io.BytesIO(raw),SimpleNamespace(_on_stream=lambda k,d:events.append([k,d])))
        self.assertEqual(result["response"],response);self.assertEqual(result["events"],events)
        self.assertEqual(result["digest"],dict(zip(("kept","calls","text"),chat.digest(response))))
        path,headers,data=f.requests[0]
        self.assertEqual(path,"/gateway/v1/chat/completions");self.assertEqual(data,body)
        self.assertEqual(headers["authorization"],"Bearer "+SECRET);self.assertNotIn("session_id",headers)

    def test_anthropic_tls_sdk_path_and_key(self):
        original={"model":"offline-fixture","content":[{"type":"text","text":"plain"}],"stop_reason":"end_turn",
                  "usage":{"input_tokens":30,"output_tokens":2}}
        f=self.fixture(lambda h:send(h,json.dumps(original).encode(),ctype="application/json"))
        body={"model":"offline-fixture","messages":[{"role":"user","content":"test"}],"stream":False,"max_tokens":50}
        result,_=self.run_tls(f,"anthropic",body=body,auth="anthropic-key",token=API_KEY)
        path,headers,data=f.requests[0]
        self.assertEqual(path,"/gateway/v1/messages?beta=true");self.assertEqual(data,body)
        self.assertEqual(headers["x-api-key"],API_KEY);self.assertEqual(headers["anthropic-version"],"2023-06-01")
        self.assertNotIn("authorization",headers);self.assertEqual(result["response"]["output"],original["content"])
        self.assertEqual(result["response"]["usage"],providers.Anthropic.usage(original))
        self.assertEqual(result["digest"]["text"],"plain")

    def test_anthropic_tls_stream_and_explicit_none(self):
        f=self.fixture(lambda h:send(h,encode(stream()),delays=True))
        body={"model":"offline-fixture","messages":[{"role":"user","content":"test"}],"stream":True,"max_tokens":50}
        result,_=self.run_tls(f,"anthropic",body=body,auth="none",token="")
        headers=f.requests[0][1]
        self.assertNotIn("authorization",headers);self.assertNotIn("x-api-key",headers)
        self.assertEqual(result["response"]["status"],"completed")

    def test_reject_wrong_ca_and_hostname(self):
        f=self.fixture(lambda h:send(h,sse(ready())))
        err,_=self.run_tls(f,ca=self.other_ca,ok=False)
        self.assertEqual(err["kind"],"Transport");self.assertFalse(f.requests)
        f2=self.fixture(lambda h:send(h,sse(ready())),cert="wrong-host")
        err,_=self.run_tls(f2,ok=False)
        self.assertEqual(err["kind"],"Transport");self.assertFalse(f2.requests)

    def test_no_redirect_forwarding_or_retry(self):
        target=self.fixture(lambda h:send(h,sse(ready())))
        origin=self.fixture(lambda h:send(h,b"moved",status=307,headers={"Location":target.origin+"/gateway/v1/responses","Retry-After":"2"}))
        err,_=self.run_tls(origin,ok=False)
        self.assertEqual((err["kind"],err["status"],err["retry_after"]),("HTTPStatusError",307,2))
        self.assertEqual(len(origin.requests),1);self.assertFalse(target.requests)

    def test_retry_after_and_echo_guard(self):
        f=self.fixture(lambda h:send(h,json.dumps({"error":{"message":"synthetic quota error"}}).encode(),status=429,ctype="application/json",headers={"Retry-After":"3"}))
        err,_=self.run_tls(f,ok=False)
        self.assertEqual((err["status"],err["retry_after"]),(429,3));self.assertIn("synthetic quota error",err["message"])
        f2=self.fixture(lambda h:send(h,json.dumps({"error":{"message":SECRET}}).encode(),status=401,ctype="application/json"))
        err,_=self.run_tls(f2,ok=False)
        self.assertEqual(err["status"],401);self.assertIn("credential material",err["message"])
        f3=self.fixture(lambda h:send(h,sse(ready([msg(SECRET)]))))
        err,_=self.run_tls(f3,ok=False)
        self.assertEqual(err["kind"],"Protocol");self.assertIn("credential material",err["message"])

    def test_tls_truncation_is_not_success(self):
        def broken(h):
            data=json.dumps({"status":"completed","output":[]}).encode()
            h.send_response(200)
            h.send_header("Content-Type","application/json")
            h.send_header("Content-Length",str(len(data)+20))
            h.end_headers()
            h.wfile.write(data);h.wfile.flush()
        f=self.fixture(broken)
        err,_=self.run_tls(f,ok=False)
        self.assertEqual(err["kind"],"Transport")
        self.assertEqual(len(f.requests),1)

    def test_reject_origin_credential_payload_and_session_before_network(self):
        f=self.fixture(lambda h:send(h,sse(ready())))
        for kwargs in [
            {"origin":"https://example.test"},
            {"base":"https://example.test/v1","origin":"https://example.test"},
            {"base":f.origin+"/v1?token=no"},
            {"base":f.origin.replace("https://","https://user@")+"/v1"},
            {"token":"real-looking-token-not-allowed"},
            {"token":"fixture-injected\nheader"},
            {"session":"bad"},
            {"body":{"model":"offline-fixture","input":[{"text":SECRET}],"stream":True}},
            {"body":{"model":"not-fixture","input":[],"stream":True}},
        ]:
            err,_=self.run_tls(f,ok=False,**kwargs)
            self.assertEqual(err["kind"],"Configuration")
        self.assertFalse(f.requests)

    def test_tls_cancel_and_timeout(self):
        def slow(h):
            time.sleep(1.2)
            send(h,sse(ready()))
        f=self.fixture(slow)
        start=time.monotonic();err,_=self.run_tls(f,ok=False,idle=1000,total=3000,cancel=150)
        self.assertEqual(err["kind"],"Cancelled");self.assertLess(time.monotonic()-start,1.0)
        f2=self.fixture(slow)
        err,_=self.run_tls(f2,ok=False,idle=180,total=2000)
        self.assertEqual(err["kind"],"Timeout")


if __name__=="__main__":unittest.main()
