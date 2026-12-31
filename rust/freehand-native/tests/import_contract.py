"""Offline adoption uses a fresh native state and never transfers credentials."""
import hashlib
import base64
import struct
import zlib
import json
import os
from pathlib import Path
import subprocess
import shutil
import tempfile
import sys
import unittest
from urllib.parse import urlsplit, parse_qs
import http.client
from contract import BIN, ROOT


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
        self.assertEqual(json.loads((native/"session.json").read_text())["title"], "not-adopted")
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

    def draft(self, folder, text, files=None, images=None):
        self.put(folder / "draft.json", {
            "text": text, "files": files if files is not None else [],
            "images": images if images is not None else [],
        })

    def test_exported_text_draft_reopens_without_sending(self):
        text = "  Pendiente: 漢字 🌄\n<script>not code</script>\t  "
        self.draft(self.folder, text)
        before = self.source_hashes()
        plan = self.plan()
        self.assertTrue(plan["draft_present"])
        self.assertEqual(plan["draft_bytes"], len(text.encode()))
        self.assertNotIn("Pendiente", json.dumps(plan))
        result = self.adopt(plan["digest"])
        sid = result["native_session"]
        self.assertNotIn("Pendiente", json.dumps(result))
        state = self.dest / "sessions" / sid
        ui = json.loads((self.dest / "ui.json").read_text())
        self.assertEqual(json.loads(ui["values"]["freehand.drafts"]), {sid: text})
        self.assertNotIn("Pendiente", (state / "transcript.json").read_text())
        self.assertNotIn("Pendiente", (state / "log/journal.jsonl").read_text())
        self.assertEqual(json.loads((state / ".state/meta.json").read_text())["model_calls"], 0)
        expected = text
        for attempt in range(2):
            proc = subprocess.Popen([BIN, "web-lab", str(self.dest)], env=self.env, cwd=self.home,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                addr = urlsplit(proc.stdout.readline().strip())
                self.assertEqual(addr.hostname, "127.0.0.1")
                headers = {"Authorization": "Bearer " + parse_qs(addr.query)["token"][0],
                           "Content-Type": "application/json"}
                conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
                try:
                    conn.request("GET", "/api/workbench/bootstrap.js", headers=headers)
                    res = conn.getresponse()
                    raw = res.read().decode()
                    self.assertEqual(res.status, 200)
                    self.assertTrue(raw.startswith("window.freehandSavedState="))
                    self.assertNotIn("<script>", raw)
                    saved = json.loads(raw.removeprefix("window.freehandSavedState=").removesuffix(";"))
                    self.assertEqual(json.loads(saved["freehand.drafts"]), {sid: expected})
                    if attempt == 0:
                        expected = "Edited offline, still unsent"
                        conn.request("POST", "/api/workbench/state", headers=headers,
                                     body=json.dumps({"client": "browser", "seq": 1, "changes": {
                                         "freehand.drafts": {sid: expected}}}))
                        res = conn.getresponse()
                        self.assertEqual(res.status, 200, res.read())
                finally:
                    conn.close()
            finally:
                proc.terminate()
                proc.communicate(timeout=10)
        self.assertNotIn(expected, (state / "transcript.json").read_text())
        self.assertEqual(before, self.source_hashes())

    def test_draft_changes_invalidate_review_including_presence(self):
        absent = self.plan()
        self.assertFalse(absent["draft_present"])
        self.draft(self.folder, "")
        empty = self.plan()
        self.assertTrue(empty["draft_present"])
        self.assertNotEqual(empty["digest"], absent["digest"])
        self.adopt(absent["digest"], ok=False)
        self.draft(self.folder, "new draft")
        self.adopt(empty["digest"], ok=False)
        current = self.plan()
        (self.folder / "draft.json").unlink()
        self.adopt(current["digest"], ok=False)
        self.assertFalse(self.dest.exists())

    def test_draft_refuses_attachments_links_and_invalid_format(self):
        draft = self.folder / "draft.json"
        for obj in [
            {"text": "yes", "images": [{"data": "fake"}], "files": []},
            {"text": "yes", "images": [], "files": [{"path": "../../outside"}]},
            {"text": "yes", "images": [], "files": [], "api_key": "never-copy"},
            {"text": "yes", "images": []},
            {"text": 1, "images": [], "files": []},
            {"text": "input\x00string", "images": [], "files": []},
            {"text": "x" * 128001, "images": [], "files": []},
            {"text": "x" * 1000001, "images": [], "files": []},
        ]:
            self.put(draft, obj)
            self.run_cmd("plan-import-snapshot", ok=False)
        draft.write_text("{bad")
        self.run_cmd("plan-import-snapshot", ok=False)
        draft.unlink()
        outside = self.root / "outside-draft.json"
        self.put(outside, {"text": "outside", "images": [], "files": []})
        draft.symlink_to(outside)
        self.run_cmd("plan-import-snapshot", ok=False)
        draft.unlink()
        os.link(outside, draft)
        self.run_cmd("plan-import-snapshot", ok=False)
        draft.unlink()
        self.assertFalse(self.dest.exists())
        self.assertEqual(json.loads(outside.read_text())["text"], "outside")

    def test_original_runtime_transcript_and_journal(self):
        # Generate the snapshot bytes with the original runtime against its
        # own synthetic local Responses server, not a hand-written transcript.
        code = """
from pathlib import Path
import sys
from fakes import FakeResponses, make_session, load_runtime, say
srv = FakeResponses([[say("respuesta real uno")], [say("respuesta real dos")]])
try:
    h = make_session(Path(sys.argv[1]), srv.url, api_key="fixture-only")
    a = load_runtime(h).Agent(h)
    a.start()
    assert a.submit("pregunta real uno") == ("replied", "respuesta real uno")
    assert a.submit("pregunta real dos") == ("replied", "respuesta real dos")
    assert len(srv.requests) == 2
finally:
    srv.close()
"""
        fixture_root = self.root / "original-runtime"
        env = {"HOME": str(self.home), "FREEHAND_HOME": str(self.home),
               "USERPROFILE": str(self.home), "PATH": os.defpath, "LANG": "C.UTF-8",
               "NO_PROXY": "127.0.0.1", "PYTHONPATH": str(ROOT / "tests"),
               "PYTHONPYCACHEPREFIX": str(self.root / "pycache")}
        result = subprocess.run([sys.executable, "-c", code, str(fixture_root)], env=env,
                                cwd=self.root, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in ["transcript.json", ".state/meta.json", "log/journal.jsonl"]:
            shutil.copyfile(fixture_root / "session" / name, self.folder / name)
        before = self.source_hashes()
        plan = self.plan()
        self.assertEqual(plan["turns"], 2)
        result = self.adopt(plan["digest"])
        native = self.dest / "sessions" / result["native_session"]
        items = json.loads((native / "transcript.json").read_text())["items"]
        self.assertEqual([item["content"] for item in items],
                         ["pregunta real uno", "respuesta real uno",
                          "pregunta real dos", "respuesta real dos"])
        self.assertEqual(before, self.source_hashes())

    @staticmethod
    def png_chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    def png(self, private_metadata=False, extra=b"", width=2, height=2):
        chunk = self.png_chunk
        header = chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        metadata = chunk(b"tEXt", b"Comment\x00SYNTHETIC_PRIVATE_IMAGE_METADATA") if private_metadata else b""
        pixels = chunk(b"IDAT", zlib.compress(b"\x00\xff\x00\x00\x00\xff\x00" * 2))
        return b"\x89PNG\r\n\x1a\n" + header + metadata + extra + pixels + chunk(b"IEND", b"")

    @staticmethod
    def inline_png(png):
        return "data:image/png;base64," + base64.b64encode(png).decode()

    def approve_images(self, digests, folder=None):
        self.put((folder or self.folder) / "import-images.json", {"schema": 1, "sha256": digests})

    def image_history(self, urls, *, journal_count=None):
        items = [{"role": "user", "content": [{"type": "input_text", "text": "See approved pictures"},
                  *[{"type": "input_image", "image_url": url, "detail": "auto"} for url in urls]]},
                 {"role": "assistant", "content": "Received"}]
        events = [{"kind": "user", "text": "See approved pictures",
                   "images": len(urls) if journal_count is None else journal_count},
                  {"kind": "assistant", "text": "Received"}]
        self.store_rich_history(items, events)

    def test_original_runtime_inline_png_and_metadata_removed(self):
        # Produce the real original Responses transcript with a user image
        # and a local synthetic peer, not a handcrafted imported transcript.
        source_png = self.png(private_metadata=True)
        image = self.root / "fixture.png"
        image.write_bytes(source_png)
        code = """
from pathlib import Path
import sys
from fakes import FakeResponses, make_session, load_runtime, say
srv = FakeResponses([[say("Approved picture received")]])
try:
    h = make_session(Path(sys.argv[1]), srv.url, api_key="fixture-only")
    mod = load_runtime(h)
    a = mod.Agent(h); a.start()
    part = mod.image_part(Path(sys.argv[2]).read_bytes())
    assert a.submit("See image", images=[part]) == ("replied", "Approved picture received")
    assert len(srv.requests) == 1
finally:
    srv.close()
"""
        fixture_root = self.root / "original-image-runtime"
        env = {"HOME": str(self.home), "FREEHAND_HOME": str(self.home),
               "USERPROFILE": str(self.home), "PATH": os.defpath, "LANG": "C.UTF-8",
               "NO_PROXY": "127.0.0.1", "PYTHONPATH": str(ROOT / "tests"),
               "PYTHONPYCACHEPREFIX": str(self.root / "pycache")}
        result = subprocess.run([sys.executable, "-c", code, str(fixture_root), str(image)], env=env,
                                cwd=self.root, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        for name in ["transcript.json", ".state/meta.json", "log/journal.jsonl"]:
            shutil.copyfile(fixture_root / "session" / name, self.folder / name)
        self.assertIn("data:image/png;base64,", self.tx.read_text())
        self.run_cmd("plan-import-snapshot", ok=False)  # no silent image adoption
        self.approve_images([hashlib.sha256(source_png).hexdigest()])
        before = self.source_hashes()
        plan = self.plan()
        self.assertEqual(plan["approved_images"], 1)
        self.assertEqual(plan["source_image_bytes"], len(source_png))
        self.assertEqual(plan["stored_image_bytes"], len(self.png()))
        result = self.adopt(plan["digest"])
        sid = result["native_session"]
        native = self.dest/"sessions"/sid
        self.assertEqual((native/"images/0001.png").read_bytes(), self.png())
        user = json.loads((native/"transcript.json").read_text())["items"][0]
        self.assertEqual(user["content"][1]["image_url"], self.inline_png(self.png()))
        self.assertNotIn(b"SYNTHETIC_PRIVATE_IMAGE_METADATA", (native/"images/0001.png").read_bytes())
        self.assertEqual(json.loads((native/".state/meta.json").read_text())["model_calls"], 0)
        self.assertEqual(before, self.source_hashes())

    def test_reference_and_embedded_pngs_reopen_scoped_http_assets(self):
        raw = self.png()
        digest = hashlib.sha256(raw).hexdigest()
        blobs = self.folder/"image-blobs"; blobs.mkdir()
        (blobs/digest).write_bytes(raw)
        self.image_history([self.inline_png(raw), "freehand-image:"+digest])
        self.approve_images([digest, digest])
        before = self.source_hashes()
        plan = self.plan()
        self.assertEqual(plan["approved_images"], 2)
        result = self.adopt(plan["digest"])
        sid = result["native_session"]
        native = self.dest/"sessions"/sid
        self.assertEqual(sorted(p.name for p in (native/"images").iterdir()), ["0001.png", "0002.png"])
        self.assertNotIn("freehand-image:", (native/"transcript.json").read_text())
        for attempt in range(2):
            proc = subprocess.Popen([BIN, "web-lab", str(self.dest)], env=self.env, cwd=self.home,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                addr = urlsplit(proc.stdout.readline().strip())
                self.assertEqual(addr.hostname, "127.0.0.1")
                headers = {"Authorization":"Bearer "+parse_qs(addr.query)["token"][0],
                           "Content-Type":"application/json"}
                conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
                def call(path, *, auth=True, body=None):
                    conn.request("GET" if body is None else "POST", path,
                                 headers=headers if auth else {},
                                 body=json.dumps(body) if body is not None else None)
                    response = conn.getresponse()
                    return response.status, response.read(), dict(response.getheaders())
                try:
                    code, body, _ = call(f"/api/sessions/{sid}?history=recent")
                    self.assertEqual(code, 200, body)
                    data = json.loads(body)
                    user = next(e for e in data["history"] if e["type"] == "user")
                    self.assertEqual(user["pictures"], ["0001.png", "0002.png"])
                    self.assertEqual(user["images"], 2)
                    ticket = data["asset_ticket"]
                    route = f"/api/sessions/{sid}/images/0001.png"
                    self.assertEqual(call(route, auth=False)[0], 403)
                    code, body, fields = call(route+"?ticket="+ticket, auth=False)
                    self.assertEqual(code, 200, body)
                    self.assertEqual(body, raw)
                    field = {k.lower(): v for k,v in fields.items()}
                    self.assertEqual(field["content-type"], "image/png")
                    self.assertEqual(field["x-content-type-options"], "nosniff")
                    self.assertEqual(call(f"/api/sessions/{sid}/images/0002.png?ticket="+ticket, auth=False)[1], raw)
                    code, body, _ = call("/api/sessions", body={"no_project":True})
                    self.assertEqual(code, 200, body)
                    other = json.loads(body)["id"]
                    self.assertEqual(call(f"/api/sessions/{other}/images/0001.png?ticket="+ticket, auth=False)[0], 403)
                    self.assertNotEqual(call(f"/api/sessions/{sid}/images/../session.json?ticket="+ticket, auth=False)[0], 200)
                    if attempt == 1:
                        code, body, _ = call(f"/api/sessions/{sid}/message", body={"text":"Continue offline","mode":"steer"})
                        self.assertEqual(code, 200, body)
                finally:
                    conn.close()
            finally:
                proc.terminate()
                proc.communicate(timeout=10)
        self.assertEqual(before, self.source_hashes())
        self.assertIn("Offline fixture response: Continue offline", (native/"transcript.json").read_text())

    def test_image_approval_and_reference_staleness_refused(self):
        raw = self.png()
        digest = hashlib.sha256(raw).hexdigest()
        blobs = self.folder/"image-blobs"; blobs.mkdir()
        file = blobs/digest
        file.write_bytes(raw)
        self.image_history(["freehand-image:"+digest])
        self.approve_images([digest])
        plan = self.plan()
        file.write_bytes(self.png(private_metadata=True))
        self.adopt(plan["digest"], ok=False)
        file.write_bytes(raw)
        approval = self.folder/"import-images.json"
        approval.write_text(approval.read_text()+" ")
        self.adopt(plan["digest"], ok=False)
        self.approve_images([digest])
        plan = self.plan()
        file.unlink()
        outside = self.root/"outside.png"; outside.write_bytes(raw)
        file.symlink_to(outside)
        self.adopt(plan["digest"], ok=False)
        file.unlink()
        os.link(outside, file)
        self.run_cmd("plan-import-snapshot", ok=False)
        file.unlink()
        self.approve_images(["0"*64])
        self.run_cmd("plan-import-snapshot", ok=False)
        self.assertFalse(self.dest.exists())
        self.assertEqual(outside.read_bytes(), raw)

    def test_malformed_or_unapproved_image_formats_refused(self):
        raw = self.png()
        digest = hashlib.sha256(raw).hexdigest()
        for bad in [
            raw[:-1], raw + b"<html>trailing</html>",
            self.png(extra=self.png_chunk(b"acTL", struct.pack(">II", 1, 0))),
            self.png(extra=self.png_chunk(b"iCCP", b"unknown profile")),
            self.png(width=8193), self.png(height=8193),
            raw[:37] + bytes([raw[37] ^ 1]) + raw[38:],
            b"<svg xmlns='http://www.w3.org/2000/svg'></svg>",
        ]:
            with self.subTest(size=len(bad)):
                self.image_history([self.inline_png(bad)])
                self.approve_images([hashlib.sha256(bad).hexdigest()])
                self.run_cmd("plan-import-snapshot", ok=False)
        for url in ["https://invalid.example/private.png", "file:///etc/passwd",
                    "freehand-image:../../auth.json", "data:image/svg+xml;base64,PHN2Zy8+"]:
            self.image_history([url])
            self.approve_images([digest])
            self.run_cmd("plan-import-snapshot", ok=False)
        self.image_history([self.inline_png(raw)], journal_count=0)
        self.approve_images([digest])
        self.run_cmd("plan-import-snapshot", ok=False)
        self.image_history([self.inline_png(raw)])
        self.approve_images([digest,digest])
        self.run_cmd("plan-import-snapshot", ok=False)
        self.approve_images(["f"*64])
        self.run_cmd("plan-import-snapshot", ok=False)
        self.image_history([self.inline_png(raw)]*5)
        self.approve_images([digest]*5)
        self.run_cmd("plan-import-snapshot", ok=False)
        self.assertFalse(self.dest.exists())

    def test_real_python_tool_history_reopens_without_replay_or_raw_contents(self):
        code = """
from pathlib import Path
import sys
from fakes import FakeResponses, make_session, load_runtime, say, call
srv = FakeResponses([
    [say("Voy a comprobar."), call("bash", 1, command="printf 'SYNTHETIC_PRIVATE_ARGUMENT' > marker.txt; printf 'SYNTHETIC_PRIVATE_OUTPUT'"),
     call("bash", 2, command="printf 'SYNTHETIC_SECOND_OUTPUT'; exit 7")],
    [say("Comprobación terminada.")]])
try:
    h = make_session(Path(sys.argv[1]), srv.url, api_key="fixture-only")
    a = load_runtime(h).Agent(h)
    a.start()
    assert a.submit("Comprueba dos herramientas") == ("replied", "Comprobación terminada.")
    assert len(srv.requests) == 2
finally:
    srv.close()
"""
        fixture_root = self.root / "original-tool-runtime"
        env = {"HOME": str(self.home), "FREEHAND_HOME": str(self.home),
               "USERPROFILE": str(self.home), "PATH": os.defpath, "LANG": "C.UTF-8",
               "NO_PROXY": "127.0.0.1", "PYTHONPATH": str(ROOT / "tests"),
               "PYTHONPYCACHEPREFIX": str(self.root / "pycache")}
        result = subprocess.run([sys.executable, "-c", code, str(fixture_root)], env=env,
                                cwd=self.root, capture_output=True, text=True, timeout=40)
        self.assertEqual(result.returncode, 0, result.stderr)
        marker = fixture_root / "work" / "marker.txt"
        self.assertEqual(marker.read_text(), "SYNTHETIC_PRIVATE_ARGUMENT")
        marker.unlink()
        for name in ["transcript.json", ".state/meta.json", "log/journal.jsonl"]:
            shutil.copyfile(fixture_root / "session" / name, self.folder / name)
        # The legacy tool-result field names a file outside the detached snapshot.
        # No output directory or file has to be present to import its metadata.
        transcript_before = self.tx.read_text()
        self.assertIn("SYNTHETIC_PRIVATE_OUTPUT", transcript_before)
        self.assertIn("SYNTHETIC_PRIVATE_ARGUMENT", transcript_before)
        source_before = self.source_hashes()
        plan = self.plan()
        self.assertEqual(plan["historical_tools"], 2)
        self.assertFalse(plan["raw_tool_contents_imported"])
        self.assertNotIn("SYNTHETIC_", json.dumps(plan))
        adopted = self.adopt(plan["digest"])
        sid = adopted["native_session"]
        native = self.dest / "sessions" / sid
        self.assertFalse(marker.exists())
        for file in self.dest.rglob("*"):
            if file.is_file():
                self.assertNotIn(b"SYNTHETIC_", file.read_bytes(), str(file))
                self.assertNotIn(str(fixture_root).encode(), file.read_bytes(), str(file))
        events = [json.loads(line) for line in (native/"log/journal.jsonl").read_text().splitlines()]
        tools = [x for x in events if x["kind"] == "imported_tool"]
        self.assertEqual([x["exit_code"] for x in tools], [0, 7])
        self.assertFalse(any(e["kind"] in ("tool_call", "tool_result") for e in events))
        items = json.loads((native/"transcript.json").read_text())["items"]
        self.assertEqual([i["content"] for i in items],
                         ["Comprueba dos herramientas", "Voy a comprobar.", "Comprobación terminada."])
        meta = json.loads((native/".state/meta.json").read_text())
        self.assertEqual(meta["native_imported_tools"], 2)
        self.assertEqual(meta["model_calls"], 0)
        self.assertEqual(meta["bash_calls"], 0)
        for attempt in range(2):
            proc = subprocess.Popen([BIN, "web-lab", str(self.dest)], env=self.env, cwd=self.home,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            try:
                addr = urlsplit(proc.stdout.readline().strip())
                self.assertEqual(addr.hostname, "127.0.0.1")
                conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
                headers = {"Authorization": "Bearer " + parse_qs(addr.query)["token"][0],
                           "Content-Type": "application/json"}
                try:
                    conn.request("GET", f"/api/sessions/{sid}?history=recent", headers=headers)
                    res = conn.getresponse()
                    self.assertEqual(res.status, 200)
                    history = json.loads(res.read())["history"]
                    cards = [x for x in history if x["type"] == "tool"]
                    self.assertEqual([x["name"] for x in cards], ["bash", "bash"])
                    self.assertEqual([x["ok"] for x in cards], [True, False])
                    self.assertIn("Historical · exit 0", cards[0]["status"])
                    self.assertIn("Historical · exit 7", cards[1]["status"])
                    self.assertTrue(all("No command was run" in x["output"] for x in cards))
                    self.assertNotIn("SYNTHETIC_", json.dumps(history))
                    if attempt == 1:
                        conn.request("POST", f"/api/sessions/{sid}/message", headers=headers,
                                     body=json.dumps({"text": "Continue offline", "mode": "steer"}))
                        res = conn.getresponse()
                        self.assertEqual(res.status, 200, res.read())
                finally:
                    conn.close()
            finally:
                proc.terminate()
                proc.communicate(timeout=10)
        self.assertFalse(marker.exists())
        self.assertEqual(source_before, self.source_hashes())
        continued = json.loads((native/"transcript.json").read_text())["items"]
        self.assertEqual(continued[-1]["content"], "Offline fixture response: Continue offline")

    def rich_question(self):
        args = {"questions": [{"title": "PRIVATE_QUESTION", "question": "PRIVATE_TEXT"}]}
        result = json.dumps({"status": "answered", "request_id": "PRIVATE_RECEIPT",
                             "answers": [{"question": "PRIVATE_TEXT", "answer": "PRIVATE_ANSWER"}]})
        items = [{"role": "user", "content": "Ask safely"},
                 {"type": "function_call", "name": "request_user_input", "call_id": "fixture-question",
                  "arguments": json.dumps(args)},
                 {"type": "function_call_output", "call_id": "fixture-question", "output": result},
                 {"role": "assistant", "content": "Done"}]
        events = [{"kind": "user", "text": "Ask safely"},
                  {"kind": "tool_call", "tool": "request_user_input", "args": json.dumps(args)},
                  {"kind": "tool_result", "tool": "request_user_input", "result": result},
                  {"kind": "assistant", "text": "Done"}]
        return items, events

    def store_rich_history(self, items, events):
        self.put(self.tx, {"items": items})
        self.rehash()
        self.journal.write_text("\n".join(json.dumps(e) for e in events)+"\n")

    def test_question_status_is_preserved_without_disclosure(self):
        items, events = self.rich_question()
        self.store_rich_history(items, events)
        plan = self.plan()
        self.assertEqual(plan["historical_tools"], 1)
        receipt = self.adopt(plan["digest"])
        session = self.dest/"sessions"/receipt["native_session"]
        historical = [json.loads(l) for l in (session/"log/journal.jsonl").read_text().splitlines()
                      if '"imported_tool"' in l]
        self.assertEqual(len(historical), 1)
        self.assertEqual(historical[0]["status"], "answered")
        self.assertNotIn("PRIVATE_", (session/"transcript.json").read_text())
        self.assertNotIn("PRIVATE_", (session/"log/journal.jsonl").read_text())

    def test_inconsistent_tool_pairs_and_unfinished_history_refused(self):
        from copy import deepcopy
        items, events = self.rich_question()
        variants = []
        bad = deepcopy(items); bad[2]["call_id"] = "wrong"; variants.append((bad, events))
        bad = deepcopy(items); bad.insert(2, deepcopy(bad[1])); variants.append((bad, events))
        bad = deepcopy(items); bad[1]["name"] = "unknown_tool"; variants.append((bad, events))
        bad = deepcopy(events); bad[1]["args"] = "{}"; variants.append((items, bad))
        bad = deepcopy(events); bad[2]["result"] = '{"status":"skipped"}'; variants.append((items, bad))
        bad = deepcopy(events); bad.pop(2); variants.append((items, bad))
        bad = deepcopy(items); bad.pop(2); variants.append((bad, events))
        bad = deepcopy(items); bad[2]["output"] = '{"status":"pending"}'
        journals = deepcopy(events); journals[2]["result"] = bad[2]["output"]; variants.append((bad, journals))
        bad = deepcopy(events); bad[2]["tool"] = "bash"; variants.append((items, bad))
        for bad_items, bad_events in variants:
            with self.subTest(items=len(bad_items), events=len(bad_events)):
                self.store_rich_history(bad_items, bad_events)
                self.run_cmd("plan-import-snapshot", ok=False)
        self.assertFalse(self.dest.exists())

    def test_bash_result_status_must_match_journal_and_be_bounded(self):
        args = json.dumps({"command":"SYNTHETIC_PRIVATE_ARGUMENT"})
        items = [{"role":"user","content":"Run sample"},
                 {"type":"function_call","name":"bash","call_id":"bash-a","arguments":args},
                 {"type":"function_call_output","call_id":"bash-a","output":"private\n[exit 0, 0.1s]"},
                 {"role":"assistant","content":"Done"}]
        events = [{"kind":"user","text":"Run sample"},
                  {"kind":"tool_call","tool":"bash","args":args},
                  {"kind":"tool_result","tool":"bash","exit_code":0,"killed":False,"duration_s":0.1,
                   "output":"/outside/should-not-be-read"},
                  {"kind":"assistant","text":"Done"}]
        self.store_rich_history(items, events)
        self.assertEqual(self.plan()["historical_tools"], 1)
        result = events[2]
        for key, value in [("exit_code", 1), ("killed", True), ("duration_s", 0.2),
                           ("duration_s", 100000.0), ("exit_code", 2**40)]:
            original = result[key]
            result[key] = value
            self.store_rich_history(items, events)
            self.run_cmd("plan-import-snapshot", ok=False)
            result[key] = original
        items[2]["output"] = "no terminal marker"
        self.store_rich_history(items, events)
        self.run_cmd("plan-import-snapshot", ok=False)
        self.assertFalse(self.dest.exists())

    def second_snapshot(self):
        second = "20261202-093000-bbcdef"
        folder = self.source / second
        shutil.copytree(self.folder, folder)
        self.put(folder / "session.json", {
            "id": second, "title": "Diseño y pruebas", "pinned": True,
            "project": "/never-open", "native_account": "never-copy",
        })
        return second, folder

    def batch_cmd(self, command, ids, *args, ok=True):
        p = subprocess.run([BIN, command, str(self.source), str(self.dest), *args, *ids],
                           env=self.env, cwd=self.home, capture_output=True, text=True, timeout=20)
        self.assertEqual(p.returncode == 0, ok, p.stderr)
        return json.loads(p.stdout) if ok else p

    def test_batch_import_all_selected_into_one_lab(self):
        second, folder = self.second_snapshot()
        self.draft(self.folder, "Draft A")
        self.draft(folder, "Draft B")
        # Invalid unselected directory and draft must not be opened.
        unselected = self.source / "20261203-010000-cccccc"
        unselected.mkdir()
        (unselected / "draft.json").write_text("{bad")
        original = self.source_hashes()
        plan = self.batch_cmd("plan-import-sessions", [second, self.sid])
        self.assertEqual(plan["total_sessions"], 2)
        self.assertEqual(plan["total_turns"], 4)
        self.assertEqual(plan["total_draft_bytes"], 14)
        self.assertEqual(plan["model_calls"], 0)
        self.assertEqual(plan, self.batch_cmd("plan-import-sessions", [self.sid, second]))
        self.assertFalse(self.dest.exists())
        receipt = self.batch_cmd("import-sessions", [self.sid, second], plan["digest"],
                                 "--operator-approved-import")
        self.assertEqual(receipt["digest"], plan["digest"])
        self.assertEqual(self.dest.stat().st_mode & 0o777, 0o700)
        mapping = {x["source_session"]: x["native_session"] for x in receipt["adopted_sessions"]}
        self.assertEqual(set(mapping), {self.sid, second})
        self.assertEqual(len(set(mapping.values())), 2)
        ui = json.loads((self.dest / "ui.json").read_text())["values"]
        self.assertEqual(json.loads(ui["freehand.drafts"]),
                         {mapping[self.sid]: "Draft A", mapping[second]: "Draft B"})
        self.assertEqual(receipt, json.loads((self.dest / "native-import-receipt.json").read_text()))
        self.assertEqual(original, self.source_hashes())
        self.assertFalse((self.dest / "auth.json").exists())
        for source, title in [(self.sid, "not-adopted"), (second, "Diseño y pruebas")]:
            native = self.dest / "sessions" / mapping[source]
            meta = json.loads((native / "session.json").read_text())
            self.assertEqual(meta["title"], title)
            self.assertIsNone(meta["cwd"])
            self.assertNotIn("native_account", meta)
            self.assertNotIn("pinned", meta)
            self.assertEqual(json.loads((native / ".state/meta.json").read_text())["model_calls"], 0)

        # Exercise the actual server entry point: both imported histories reopen
        # and one can continue offline without changing the other.
        proc = subprocess.Popen([BIN, "web-lab", str(self.dest)], env=self.env, cwd=self.home,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            addr = urlsplit(proc.stdout.readline().strip())
            self.assertEqual(addr.hostname, "127.0.0.1")
            headers = {"Authorization": "Bearer " + parse_qs(addr.query)["token"][0],
                       "Content-Type": "application/json"}
            def request(path, body=None):
                conn = http.client.HTTPConnection(addr.hostname, addr.port, timeout=10)
                try:
                    conn.request("GET" if body is None else "POST", path,
                                 body=json.dumps(body) if body is not None else None, headers=headers)
                    res = conn.getresponse()
                    raw = res.read()
                    self.assertEqual(res.status, 200, raw)
                    return json.loads(raw)
                finally:
                    conn.close()
            for source, title in [(self.sid, "not-adopted"), (second, "Diseño y pruebas")]:
                data = request(f"/api/sessions/{mapping[source]}?history=recent")
                self.assertEqual(data["state"]["title"], title)
                self.assertIn("Second reply", json.dumps(data))
            request(f"/api/sessions/{mapping[second]}/message", {"text": "Only second", "mode": "steer"})
            other = request(f"/api/sessions/{mapping[self.sid]}?history=recent")
            self.assertNotIn("Only second", json.dumps(other))
        finally:
            proc.terminate()
            proc.communicate(timeout=10)
        self.assertEqual(original, self.source_hashes())
        self.batch_cmd("import-sessions", [self.sid, second], plan["digest"],
                       "--operator-approved-import", ok=False)

    def test_batch_rejects_stale_or_changed_selection(self):
        second, folder = self.second_snapshot()
        ids = [self.sid, second]
        self.draft(folder, "Draft 2")
        plan = self.batch_cmd("plan-import-sessions", ids)
        self.batch_cmd("import-sessions", [self.sid], plan["digest"],
                       "--operator-approved-import", ok=False)
        self.batch_cmd("import-sessions", ids, plan["digest"], "--not-approved", ok=False)
        self.draft(folder, "Changed Draft")
        self.batch_cmd("import-sessions", ids, plan["digest"], "--operator-approved-import", ok=False)
        self.draft(folder, "Draft 2")
        with (folder / "log/journal.jsonl").open("a") as f:
            f.write('{"kind":"reasoning","text":"changed"}\n')
        self.batch_cmd("import-sessions", ids, plan["digest"], "--operator-approved-import", ok=False)
        self.assertFalse(self.dest.exists())
        self.assertFalse(list(self.root.glob(".threadcrest-import-*")))

    def test_batch_refuses_unsupported_and_duplicate_selections(self):
        second, folder = self.second_snapshot()
        ids = [self.sid, second]
        for invalid in [[], [self.sid, self.sid], [f"20261203-010000-{i:06x}" for i in range(17)]]:
            self.batch_cmd("plan-import-sessions", invalid, ok=False)
        with (folder / "log/journal.jsonl").open("a") as f:
            f.write('{"kind":"tool_call","args":"never-copy"}\n')
        self.batch_cmd("plan-import-sessions", ids, ok=False)
        self.assertFalse(self.dest.exists())

    def test_custom_title_validation(self):
        session = self.folder / "session.json"
        for title in [False, "x" * 201, "newline\n", " trailing "]:
            self.put(session, {"id": self.sid, "title": title})
            self.run_cmd("plan-import-snapshot", ok=False)
        self.put(session, {"id": self.sid})
        plan = self.plan()
        self.assertFalse(plan["custom_title"])
        self.adopt(plan["digest"])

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
