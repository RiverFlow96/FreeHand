"""Offline adoption uses a fresh native state and never transfers credentials."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from urllib.parse import urlsplit, parse_qs
import http.client
from contract import BIN


class ImportContract(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="threadcrest-import-contract-")
        self.root = Path(self.temp.name)
        self.source = self.root / "snapshot"
        self.source.mkdir(mode=0o700)
        self.dest = self.root / "adopted"
        self.sid = "20261201-123000-abcdef"
        self.folder = self.source / self.sid
        self.folder.mkdir(mode=0o700)
        for sub in [".state", "log"]:
            (self.folder / sub).mkdir()
        (self.source / ".threadcrest-detached-snapshot-v1").write_text("detached finalized session snapshot\n")
        self.put(self.folder / "session.json", {"id":self.sid,"cwd":"/not-adopted","title":"not-adopted","native_account":"never-copy"})
        self.put(self.source / "auth.json", {"access_token":"synthetic-never-copy"})
        self.put(self.folder / "config.json", {"api_key":"synthetic-never-copy"})
        self.make_history()
        self.home = self.root / "fake-home"
        self.home.mkdir()
        self.env = {**os.environ,"HOME":str(self.home),"FREEHAND_HOME":str(self.home),"USERPROFILE":str(self.home),"PATH":""}

    def tearDown(self):
        self.assertEqual(list(self.home.iterdir()), [])
        self.temp.cleanup()

    @staticmethod
    def put(file, value):
        file.write_text(json.dumps(value))

    def make_history(self):
        self.items = [
            {"role":"user","content":[{"type":"input_text","text":"Hola, ¿qué tal?"}]},
            {"type":"reasoning","id":"synthetic-reasoning","summary":[{"type":"summary_text","text":"not-copied"}]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"¡Muy bien!"}]},
            {"type":"message","role":"developer","content":[{"type":"input_text","text":"[harness] turn 1 | context 1 tokens | total in 1 (0 cached) out 1 | 0.1 min elapsed"}]},
            {"role":"user","content":"Second message"},
            {"role":"assistant","content":"Second reply"}
        ]
        self.tx = self.folder / "transcript.json"
        self.put(self.tx,{"items":self.items})
        self.meta = self.folder / ".state/meta.json"
        self.rehash()
        self.journal = self.folder / "log/journal.jsonl"
        self.journal.write_text("\n".join(json.dumps(x) for x in [
            {"kind":"user","text":"Hola, ¿qué tal?","images":0},
            {"kind":"model_call","status":"completed","request":"not-copied"},
            {"kind":"assistant","text":"¡Muy bien!"},
            {"kind":"user","text":"Second message"},
            {"kind":"assistant","text":"Second reply"},
        ])+"\n")

    def rehash(self, status="idle"):
        self.put(self.meta,{"status":status,"turn":2,"transcript_sha":hashlib.sha256(self.tx.read_bytes()).hexdigest(),"transcript_edit_pending":False})

    def run_cmd(self, cmd, *extra, ok=True):
        p = subprocess.run([BIN,cmd,str(self.source),self.sid,str(self.dest),*extra],
                           env=self.env,cwd=self.home,capture_output=True,text=True,timeout=20)
        self.assertEqual(p.returncode == 0,ok,p.stderr)
        return json.loads(p.stdout) if ok else p

    def plan(self):
        return self.run_cmd("plan-import-snapshot")

    def adopt(self, digest, ok=True):
        return self.run_cmd("import-snapshot",digest,"--operator-approved-import",ok=ok)

    def source_hashes(self):
        return {str(p.relative_to(self.source)):hashlib.sha256(p.read_bytes()).hexdigest()
                for p in self.source.rglob("*") if p.is_file()}

    def test_dry_run_confirm_and_restart(self):
        prior = self.source_hashes()
        plan = self.plan()
        self.assertEqual(plan["turns"], 2)
        self.assertEqual(plan["model_calls"], 0)
        self.assertFalse(self.dest.exists())
        self.assertEqual(prior,self.source_hashes())
        result = self.adopt(plan["digest"])
        self.assertEqual(prior,self.source_hashes())
        new_id = result["native_session"]
        self.assertNotEqual(new_id,self.sid)
        native = self.dest / "sessions" / new_id
        items = json.loads((native/"transcript.json").read_text())["items"]
        self.assertEqual([i["content"] for i in items],["Hola, ¿qué tal?","¡Muy bien!","Second message","Second reply"])
        self.assertFalse((self.dest/"auth.json").exists())
        self.assertNotIn("never-copy",(native/"session.json").read_text())
        self.assertEqual(json.loads((native/".state/meta.json").read_text())["model_calls"],0)
        # Exercise actual browser backend entry point twice, no use of real providers.
        for attempt in range(2):
            proc = subprocess.Popen([BIN,"web-lab",str(self.dest)],env=self.env,cwd=self.home,
                                    stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
            try:
                addr = urlsplit(proc.stdout.readline().strip())
                self.assertEqual(addr.hostname,"127.0.0.1")
                conn = http.client.HTTPConnection(addr.hostname, addr.port,timeout=10)
                conn.request("GET",f"/api/sessions/{new_id}?history=recent",
                             headers={"Authorization":"Bearer "+parse_qs(addr.query)["token"][0]})
                res = conn.getresponse()
                raw = res.read()
                self.assertEqual(res.status,200,raw)
                self.assertIn("Second reply",json.dumps(json.loads(raw)))
                conn.close()
                if attempt == 1:
                    conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
                    conn.request("POST", f"/api/sessions/{new_id}/message",
                                 body=json.dumps({"text":"Continue offline","mode":"steer"}),
                                 headers={"Authorization":"Bearer "+parse_qs(addr.query)["token"][0],
                                          "Content-Type":"application/json"})
                    res=conn.getresponse()
                    self.assertEqual(res.status,200,res.read())
                    conn.close()
            finally:
                proc.terminate()
                proc.communicate(timeout=10)
        continued=json.loads((native/"transcript.json").read_text())["items"]
        self.assertEqual(continued[-2]["content"],"Continue offline")
        self.assertEqual(continued[-1]["content"],"Offline fixture response: Continue offline")
        self.assertEqual(json.loads((native/".state/meta.json").read_text())["model_calls"],0)
        self.assertEqual(prior,self.source_hashes())
        self.adopt(plan["digest"],ok=False)

    def test_reject_digest_change(self):
        plan = self.plan()
        with self.journal.open("a") as f:
            f.write('{"kind":"reasoning","text":"changed"}\n')
        self.adopt(plan["digest"],ok=False)
        self.assertFalse(self.dest.exists())

    def test_reject_unfinished_and_trailing(self):
        self.rehash("running")
        self.run_cmd("plan-import-snapshot",ok=False)
        self.rehash()
        with self.journal.open("a") as f:
            f.write("{")
        self.run_cmd("plan-import-snapshot",ok=False)
        self.assertFalse(self.dest.exists())

    def test_reject_tools_images_and_conflicting_history(self):
        original = self.journal.read_text()
        for event in [{"kind":"tool_call","args":"synthetic"},{"kind":"user","text":"image","images":1},
                      {"kind":"assistant","text":"not in transcript"}]:
            self.journal.write_text(original+json.dumps(event)+"\n")
            self.run_cmd("plan-import-snapshot",ok=False)
        self.journal.write_text(original)
        self.items[0]["content"].append({"type":"input_image","image_url":"data:synthetic"})
        self.put(self.tx,{"items":self.items})
        self.rehash()
        self.run_cmd("plan-import-snapshot",ok=False)

    def test_refuse_symlink_hardlink_existing_dest_unmarked(self):
        plan = self.plan()
        self.dest.mkdir()
        self.adopt(plan["digest"],ok=False)
        self.dest.rmdir()
        other = self.root / "outside"
        self.tx.rename(other)
        self.tx.symlink_to(other)
        self.run_cmd("plan-import-snapshot",ok=False)
        self.tx.unlink()
        os.link(other,self.tx)
        self.run_cmd("plan-import-snapshot",ok=False)
        self.tx.unlink()
        other.rename(self.tx)
        (self.source/".threadcrest-detached-snapshot-v1").unlink()
        self.run_cmd("plan-import-snapshot",ok=False)


if __name__ == "__main__":
    unittest.main()
