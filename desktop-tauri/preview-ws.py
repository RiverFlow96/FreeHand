#!/usr/bin/env python3
"""Developer-only, disposable TLS peer for the native Threadcrest preview.

The desktop runs in Rust. This stdlib-only test harness never contacts an AI
provider, reads credentials or opens a project. It uses an ephemeral local CA.
"""
import argparse
import base64
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import select
import shutil
import ssl
import struct
import subprocess
import tempfile
import threading
import time
from urllib.parse import urlsplit, parse_qs
import uuid

GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def certificates(root):
    openssl = shutil.which("openssl")
    if not openssl:
        raise RuntimeError("OpenSSL is required for the disposable preview CA")
    def run(*args):
        subprocess.run([openssl, *args], cwd=root, check=True, timeout=20,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    run("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-keyout", "root.key", "-out", "root.pem", "-subj", "/CN=Threadcrest local TEST",
        "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    run("req", "-new", "-newkey", "rsa:2048", "-nodes", "-keyout", "server.key",
        "-out", "server.csr", "-subj", "/CN=Threadcrest local TEST peer")
    (root/"server.ext").write_text("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n")
    run("x509","-req","-in","server.csr","-CA","root.pem","-CAkey","root.key",
        "-CAcreateserial","-days","1","-out","server.pem","-extfile","server.ext")


def read_exact(stream,n):
    out=bytearray()
    while len(out)<n:
        chunk=stream.read(n-len(out))
        if not chunk:raise EOFError
        out.extend(chunk)
    return bytes(out)


def read_json_frame(h):
    a,b=read_exact(h.rfile,2);n=b&127
    if n==126:n=struct.unpack("!H",read_exact(h.rfile,2))[0]
    elif n==127:n=struct.unpack("!Q",read_exact(h.rfile,8))[0]
    if not b&128 or a!=0x81 or n>1_000_000:raise ValueError("unexpected fixture frame")
    key=read_exact(h.rfile,4);raw=read_exact(h.rfile,n)
    return json.loads(bytes(c^key[i%4] for i,c in enumerate(raw)))


def send(h,obj):
    data=json.dumps(obj).encode();n=len(data)
    head=b"\x81"+(bytes([n]) if n<126 else b"\x7e"+struct.pack("!H",n) if n<65536 else b"\x7f"+struct.pack("!Q",n))
    h.wfile.write(head+data);h.wfile.flush()


def response(rid,output):
    return {"type":"response.completed","response":{"id":rid,"model":"offline-fixture","status":"completed",
            "output":output,"usage":{"input_tokens":10,"output_tokens":2}}}


def assistant(text):
    return {"type":"message","role":"assistant","id":uuid.uuid4().hex,
            "content":[{"type":"output_text","text":text}]}


def last_user(body):
    for it in reversed(body.get("input",[])):
        if it.get("role")=="user":
            return " ".join(p.get("text","") for p in it.get("content",[]) if isinstance(p,dict))
    return ""


class Peer(BaseHTTPRequestHandler):
    protocol_version="HTTP/1.1"
    rbufsize=0
    def log_message(self,*args):pass
    def do_POST(self):
        try:
            n=int(self.headers.get("Content-Length",0))
            if n>1_000_000:raise ValueError
            body=json.loads(read_exact(self.rfile,n))
            if self.path!="/v1/responses" or body.get("model")!="offline-fixture" or self.headers.get("Authorization"):
                self.send_error(403);return
            raw=b"data: "+json.dumps(response(uuid.uuid4().hex,[assistant("TEST · HTTPS fallback. No real model was called.")])).encode()+b"\n\n"
            self.send_response(200);self.send_header("Content-Type","text/event-stream")
            self.send_header("Content-Length",str(len(raw)));self.end_headers();self.wfile.write(raw)
        except (OSError,EOFError,ValueError,TypeError):pass
    def do_GET(self):
        try:
            if self.path!="/v1/responses" or self.headers.get("Authorization"):self.send_error(403);return
            key=self.headers.get("Sec-WebSocket-Key")
            if not key:self.send_error(400);return
            accept=base64.b64encode(hashlib.sha1((key+GUID).encode()).digest()).decode()
            self.send_response(101);self.send_header("Connection","Upgrade");self.send_header("Upgrade","websocket")
            self.send_header("Sec-WebSocket-Accept",accept);self.end_headers();self.wfile.flush()
            self.connection.settimeout(3)
            body=read_json_frame(self)
            if body.get("type")!="response.create" or body.get("model")!="offline-fixture":return
            rid=uuid.uuid4().hex;send(self,{"type":"response.created","response":{"id":rid}})
            if any(x.get("type")=="function_call_output" for x in body.get("input",[])[-3:]):
                send(self,response(rid,[assistant("TEST · Tool completed once; the follow-up is in the history.")]));return
            tool="tool" in last_user(body).lower() or "herramienta" in last_user(body).lower()
            deadline=time.monotonic()+6
            steering=None
            while time.monotonic()<deadline:
                readable=self.connection.pending() or select.select([self.connection],[],[],.6)[0]
                if readable:
                    steering=read_json_frame(self)
                    if steering.get("type")!="response.steer" or steering.get("previous_response_id")!=rid:return
                    send(self,{"type":"response.steer.accepted","steer":{"id":uuid.uuid4().hex,"previous_response_id":rid}})
                    break
                send(self,{"type":"response.output_text.delta","delta":"."})
            if tool:
                send(self,response(rid,[{"type":"function_call","call_id":uuid.uuid4().hex,"name":"fixture_echo",
                                        "arguments":json.dumps({"text":"TEST fixture tool"})}]))
                return
            send(self,response(rid,[assistant("TEST · The initial response finished. No real model was called.")]))
            if steering:
                rid2=uuid.uuid4().hex;send(self,{"type":"response.created","response":{"id":rid2}})
                send(self,response(rid2,[assistant("TEST · Your mid-turn message was incorporated.")]))
        except (OSError,EOFError,ValueError,TypeError):pass


def test_backend(binary,root,spec):
    proc=subprocess.Popen([str(binary),"web-lab-ws",str(root/"lab")],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    try:
        proc.stdin.write(json.dumps(spec));proc.stdin.close();proc.stdin=None
        url=urlsplit(proc.stdout.readline().strip())
        if url.hostname!="127.0.0.1":raise RuntimeError("native fixture did not start")
        token=parse_qs(url.query)["token"][0]
        def request(path,body=None):
            conn=http.client.HTTPConnection("127.0.0.1",url.port,timeout=5)
            try:
                conn.request("GET" if body is None else "POST",path,None if body is None else json.dumps(body),
                             {"Authorization":"Bearer "+token,"Content-Type":"application/json"})
                result=conn.getresponse();raw=result.read()
                if result.status!=200:raise RuntimeError(f"fixture request failed: {result.status}")
                return json.loads(raw)
            finally:conn.close()
        sid=request("/api/sessions",{"no_project":True})["id"]
        path=f"/api/sessions/{sid}"
        assert request(path+"/message",{"text":"initial","mode":"steer"})["result"]=="started"
        time.sleep(.2)
        assert request(path+"/message",{"text":"steer","mode":"steer"})["result"]=="queued"
        deadline=time.monotonic()+10
        while time.monotonic()<deadline:
            page=request(path)
            if not page["state"]["busy"]:
                items=json.loads((root/"lab"/"sessions"/sid/"transcript.json").read_text())["items"]
                user=[p["text"] for i in items if i.get("role")=="user" for p in i.get("content",[])]
                assert user==["initial","steer"],user;print("TEST preview TLS/composer check passed.");return
            time.sleep(.05)
        raise RuntimeError("fixture did not finish")
    finally:
        if proc.poll() is None:proc.terminate()
        proc.wait(timeout=5)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary",type=Path,help="Compiled desktop binary (or native CLI with --self-test)")
    p.add_argument("--self-test",action="store_true",help="Exercise the native HTTP composer without a display")
    args=p.parse_args()
    base=Path(__file__).resolve().parent
    binary=(args.binary or (base.parent/"rust/freehand-native/target/debug/freehand-native" if args.self_test else base/"target/debug/freehand-tauri-fixture")).resolve()
    if not binary.is_file():p.error(f"Build first; binary missing: {binary}")
    with tempfile.TemporaryDirectory(prefix="freehand-ws-preview-") as tmp:
        root=Path(tmp);certificates(root)
        server=ThreadingHTTPServer(("127.0.0.1",0),Peer);server.daemon_threads=True
        ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER);ctx.minimum_version=ssl.TLSVersion.TLSv1_2
        ctx.load_cert_chain(root/"server.pem",root/"server.key")
        server.socket=ctx.wrap_socket(server.socket,server_side=True)
        thread=threading.Thread(target=server.serve_forever,daemon=True);thread.start()
        origin=f"https://127.0.0.1:{server.server_port}"
        spec={"base":origin+"/v1","approved_origin":origin,"ca_pem":(root/"root.pem").read_text()}
        try:
            if args.self_test:test_backend(binary,root,spec)
            else:
                config=root/"peer.json";config.write_text(json.dumps(spec))
                subprocess.run([str(binary),"--ws-fixture",str(root/"lab"),str(config)],check=True)
        finally:server.shutdown();server.server_close();thread.join(timeout=2)


if __name__=="__main__":main()
