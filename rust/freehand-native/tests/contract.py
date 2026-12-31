"""Exercise the native CLI/loopback service from a separate process, without credentials."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from urllib.parse import parse_qs, urlsplit, urlencode

ROOT = Path(__file__).resolve().parents[3]
BIN = Path(os.environ.get("FREEHAND_NATIVE_BIN", Path(__file__).resolve().parents[1] / "target" / "debug" / ("freehand-native.exe" if os.name == "nt" else "freehand-native"))).resolve()


class NativeContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.home = tempfile.TemporaryDirectory(prefix="freehand-native-fixture-")
        env = {**os.environ, "HOME": cls.home.name, "USERPROFILE": cls.home.name,
               "FREEHAND_HOME": cls.home.name, "PATH": ""}
        cls.env = env
        cls.process = subprocess.Popen([BIN, "web-fixture"], cwd=cls.home.name, env=env,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        url = urlsplit(cls.process.stdout.readline().strip())
        assert url.hostname == "127.0.0.1" and url.port
        cls.host = url.netloc
        cls.port = url.port
        cls.token = parse_qs(url.query)["token"][0]

    @classmethod
    def tearDownClass(cls):
        cls.process.terminate()
        cls.process.communicate(timeout=5)
        assert not list(Path(cls.home.name).iterdir()), "fixture unexpectedly wrote to user storage"
        cls.home.cleanup()

    def request(self, path, method="GET", token=True, headers=None, data=None):
        h = {} if not token else {"Authorization": "Bearer " + self.token}
        h.update(headers or {})
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            c.request(method, path, body=data, headers=h)
            r = c.getresponse()
            return r.status, r.read(), dict(r.getheaders())
        finally:
            c.close()

    def load(self, path, **kwargs):
        status, raw, _ = self.request(path, **kwargs)
        return status, json.loads(raw)

    def test_binary_no_python_path_and_history(self):
        raw = json.dumps({"items": [None, {"role":"assistant","content":"prior"},
                         {"role":"user","content":"<context>hidden</context>\nHello 🌄\nnext"}]}).encode()
        result = subprocess.check_output([BIN, "inspect-history"], input=raw, cwd=self.home.name, env=self.env)
        data = json.loads(result)
        self.assertEqual(data["title"], "Hello 🌄")
        self.assertEqual(len(data["items"]), 2)
        self.assertIn(b"freehand-native 0.3.0", subprocess.check_output([BIN,"--version"], env=self.env))

    def test_static_original_assets(self):
        status, body, h = self.request("/", token=False)
        self.assertEqual(status, 200)
        original = (ROOT / "src/freehand/web/index.html").read_bytes()
        self.assertEqual(body, original.replace(b'<html lang="en">',b'<html lang="en" data-theme="dark">',1))
        self.assertIn("frame-ancestors 'none'", h["content-security-policy"])
        for file in (ROOT / "src/freehand/web").iterdir():
            if file.suffix in (".js",".svg",".css"):
                code, raw, h = self.request("/"+file.name, token=False)
                self.assertEqual(code, 200, file.name)
                self.assertEqual(hashlib.sha256(raw).digest(), hashlib.sha256(file.read_bytes()).digest(), file.name)
                self.assertEqual(h["x-content-type-options"], "nosniff")
        self.assertEqual(self.request("/pane",token=False)[0],200)

    def test_authentication_and_dns_rebinding(self):
        for path in ["/api/ping","/api/state","/api/sessions/native-fixture","/api/workbench/bootstrap.js"]:
            self.assertEqual(self.request(path, token=False)[0],403)
            self.assertEqual(self.request(path, headers={"Authorization":"Bearer bad"})[0],403)
        self.assertEqual(self.request("/",token=False,headers={"Host":"attacker.example"})[0],403)
        self.assertEqual(self.request("/api/ping",headers={"Origin":"https://attacker.example"})[0],403)
        self.assertEqual(self.request("/?token=wrong",token=False)[0],403)
        self.assertEqual(self.request("/api/ping?token="+self.token,token=False)[0],403)
        self.assertEqual(self.load("/api/ping")[1]["build"],"native-fixture")

    def test_session_state_and_history(self):
        status, overview = self.load("/api/state")
        self.assertEqual(status,200)
        self.assertFalse(overview["ready"])
        row=overview["no_project"]["sessions"][0]
        self.assertEqual(row["id"],"native-fixture")
        status, opening=self.load("/api/sessions/native-fixture?history=recent")
        self.assertEqual(status,200)
        self.assertEqual(opening["state"]["title"],row["title"])
        self.assertEqual([item["type"] for item in opening["history"]],["user","assistant"])
        self.assertIn("No AI provider",opening["history"][1]["text"])
        self.assertEqual(opening["seq"],0)
        self.assertEqual(self.load("/api/sessions/native-fixture?history=recent&before=invalid")[0],400)

    def test_scoped_tickets_and_sse(self):
        scope=urlencode({"scope":"/api/workbench/bootstrap.js"})
        status, data=self.load("/api/ticket?"+scope)
        self.assertEqual(status,200)
        ticket=data["ticket"]
        self.assertNotEqual(ticket,self.token)
        self.assertEqual(self.request("/api/workbench/bootstrap.js?ticket="+ticket,token=False)[0],200)
        self.assertEqual(self.request("/api/state?ticket="+ticket,token=False)[0],403)
        self.assertEqual(self.request("/api/ticket?"+scope+"&ticket="+ticket,token=False)[0],403)
        self.assertEqual(self.load("/api/ticket?scope=%2Fapi%2Fstate")[0],400)
        opening=self.load("/api/sessions/native-fixture")[1]
        ticket=opening["asset_ticket"]
        self.assertEqual(self.request("/api/workbench/bootstrap.js?ticket="+ticket,token=False)[0],403)
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request("GET","/api/sessions/native-fixture/events?after=0&ticket="+ticket)
            r=c.getresponse()
            self.assertEqual(r.status,200)
            self.assertTrue(r.getheader("content-type").startswith("text/event-stream"))
            line=r.readline()
            self.assertTrue(line.startswith(b"data: "),line)
            event=json.loads(line[6:])
            self.assertEqual(event["type"],"hello")
            self.assertEqual(event["state"]["id"],"native-fixture")
        finally:
            c.close()

    def test_mutations_and_unknown_routes_fail_closed(self):
        for path in ["/api/sessions","/api/sessions/native-fixture/message","/api/shutdown","/api/workbench/connection"]:
            self.assertEqual(self.request(path,method="POST",headers={"Content-Type":"application/json"},data="{}")[0],501)
            self.assertEqual(self.request(path,method="POST",token=False,data="{}")[0],403)
        self.assertEqual(self.request("/api/sessions/secret")[0],501)
        self.assertEqual(self.request("/../../etc/passwd")[0],501)
        self.assertEqual(self.request("/%2e%2e/%2e%2e/etc/passwd",token=False)[0],403)
        self.assertEqual(self.load("/api/state")[1]["no_project"]["count"],1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
