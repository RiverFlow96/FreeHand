"""Independent differential tests with original Python session/history readers.

Everything is synthetic; the native binary gets an empty PATH and a private HOME.
No auth, provider, workspace commands or actual session directories are used.
"""
from __future__ import annotations

import base64
import hashlib
import http.client
import json
import os
import random
from pathlib import Path
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from urllib.parse import parse_qs, urlsplit, urlencode
from unittest.mock import patch
from freehand import session
from freehand.control import HistoryIndex, history
from freehand.server import Hub
from contract import BIN

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/NxsAAAAASUVORK5CYII=")


def put(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")


def make(root, sid, *, project=None, pinned=False, archived=False, turns=1, asked=10, title=None):
    folder=root/sid
    put(folder/"session.json", {"id":sid,"cwd":str(project or root/"scratch"),"project": str(project) if project else None,
        "interactive":True,"pinned":pinned,"archived":archived, **({"title":title} if title else {})})
    put(folder/".state/meta.json", {"turn":turns, "model_calls":turns+1,"bash_calls":3})
    put(folder/"messages.json", [{"time":asked}] if turns else [])
    put(folder/"transcript.json", {"items":[{"role":"user","content":"<context>private</context>\nA conversation 🌄"},{"role":"assistant","content":"response"}]})
    (folder/"log").mkdir()
    (folder/"log/journal.jsonl").write_text("",encoding="utf-8")
    return folder


def journal(folder, events):
    with (folder/"log/journal.jsonl").open("wb") as out:
        for ev in events:
            out.write((json.dumps(ev,ensure_ascii=False)+"\n").encode())
        # Broken trailing record is intentionally ignored by the snapshot reader.
        out.write(b'{"kind":"assistant","text":')


def digest(root):
    return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in root.rglob("*") if p.is_file() and not p.is_symlink()}


class SnapshotContract(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp=tempfile.TemporaryDirectory(prefix="freehand-session-contract-")
        cls.base=Path(cls.tmp.name)
        cls.root=cls.base/"sessions";cls.root.mkdir()
        cls.home=cls.base/"home";cls.home.mkdir()
        cls.a=make(cls.root,"a",asked=100)
        cls.b=make(cls.root,"b",asked=200,pinned=True,title="Pinned")
        cls.c=make(cls.root,"c",asked=300,archived=True)
        cls.d=make(cls.root,"d",asked=400,project=cls.base/"project")
        make(cls.root,"empty",turns=0)
        (cls.root/"malformed").mkdir();(cls.root/"malformed/session.json").write_text("{bad")
        # A symlinked session directory must not expose other data.
        outside=make(cls.base,"outside",title="OUTSIDE PRIVATE")
        if os.name!="nt":
            (cls.root/"symlink").symlink_to(outside,target_is_directory=True)
        (cls.a/"images").mkdir()
        (cls.a/"images/0001.png").write_bytes(PNG)
        (cls.a/"images/0003.png").write_bytes(PNG+b"later")
        if os.name!="nt":
            (cls.a/"images/0004.png").symlink_to(outside/"session.json")
            marker=outside/"synthetic-marker.txt"; marker.write_bytes(b"SYNTHETIC OUTSIDE MARKER")
            os.link(marker,cls.a/"images/0005.png")
        outputs=cls.a/"log/outputs"; outputs.mkdir()
        output=outputs/"command.txt";output.write_text("$ echo hi\nhi\n")
        journal(cls.a,[
            {"kind":"user","text":"<context>omitted</context>\n Hello 🌄 ","ts":1,"images":1},
            {"kind":"reasoning","text":"Thinking","ts":2},
            {"kind":"tool_call","tool":"bash","args":json.dumps({"command":"echo hi"})},
            {"kind":"tool_result","tool":"bash","exit_code":0,"duration_s":0.2,"output":str(output),"ts":3},
            {"kind":"assistant","text":"done","ts":4,"turn":1},
            {"kind":"user","text":"queued","queued":True,"ts":5},
            {"kind":"turn_end","status":"done","summary":"OK","ts":6,"turn":1},
            {"kind":"user","text":"to withdraw","images":1,"ts":7},
            {"kind":"assistant","text":"discarded","ts":8},
            {"kind":"rewind","users":1},
            {"kind":"user","text":"replacement","images":1,"ts":9},
            {"kind":"assistant","text":"cut","ts":10},
            {"kind":"interrupt","ts":11},
            {"kind":"turn_resume","ts":11.5},
            {"kind":"turn_end","status":"done","ts":11.75},
            {"kind":"compaction","tokens_before":10000,"estimated_tokens_after":3000},
            {"kind":"changes","files":[{"path":"file"}],"commit":"a","to":"b"},
            {"kind":"transcript_edit","when":"between turns","items_before":20,"items_after":12,"tokens_before":48200,"tokens_after_est":9600,"images_before":2,"images_after":1},
            {"kind":"transcript_edit","viewed":[{"w":1400,"h":954},{"kb":12}],"previews":[{"name":"preview"}]},
            {"kind":"tool_call","tool":"apply_patch","args":"{\"patch\":\"sample\"}"},
            {"kind":"interrupt","ts":12},
            {"kind":"refusal"},
        ])
        events=[]
        for i in range(45):
            events.extend([{"kind":"user","text":f"question {i}","ts":i+1},{"kind":"assistant","text":f"answer {i}","ts":i+2}])
        journal(cls.b,events)
        journal(cls.d,[{"kind":"user","text":"bonjour","ts":1},{"kind":"assistant","text":"bonjour aussi","ts":2}])
        cls.random_folders=[]
        randomizer=random.Random(42627)
        for i in range(24):
            folder=make(cls.root,f"random-{i:02d}",project=cls.base/"random",asked=500+i)
            events=[];count=0
            for j in range(70):
                if count and randomizer.random()<0.19:
                    count=randomizer.randrange(count+1)
                    events.append({"kind":"rewind","users":count})
                else:
                    events.extend([
                        {"kind":"user","text":f"question {j} </context> literal 🌄", "ts":j+1},
                        {"kind":"assistant","text":f"answer {j}", "ts":j+2}
                    ])
                    count+=1
                    if randomizer.random()<0.25:
                        events.append({"kind":"user","text":"queued", "queued":True,"ts":j+3})
            journal(folder,events)
            cls.random_folders.append(folder)
        cls.legacy=make(cls.root,"legacy",project=cls.base/"random",asked=321)
        full="長"*4000+"a restored suffix 🌄"
        put(cls.legacy/"transcript.json",{"items":[{"role":"user","content":"Legacy"},{"role":"assistant","content":[{"type":"text","text":full}]}]})
        journal(cls.legacy,[{"kind":"user","text":"Legacy","ts":1},{"kind":"assistant","text":full[:4000],"ts":2}])
        cls.before=digest(cls.root)
        env={**os.environ,"HOME":str(cls.home),"USERPROFILE":str(cls.home),"FREEHAND_HOME":str(cls.home),"PATH":""}
        cls.proc=subprocess.Popen([BIN,"web-sessions",str(cls.root)],cwd=cls.home,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        u=urlsplit(cls.proc.stdout.readline().strip())
        assert u.hostname=="127.0.0.1",cls.proc.stderr.read()
        cls.port=u.port;cls.token=parse_qs(u.query)["token"][0]

    @classmethod
    def tearDownClass(cls):
        cls.proc.terminate();cls.proc.communicate(timeout=5)
        assert digest(cls.root)==cls.before,"snapshot was modified"
        assert not list(cls.home.iterdir()),"user storage was touched"
        cls.tmp.cleanup()

    def request(self,path,*,token=True,headers=None,method="GET"):
        h={"Authorization":"Bearer "+self.token} if token else {}
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request(method,path,headers=h)
            r=c.getresponse()
            return r.status,r.read(),dict(r.getheaders())
        finally:c.close()

    def get(self,path,expected=200,**kw):
        status,body,_=self.request(path,**kw)
        self.assertEqual(status,expected,body)
        return json.loads(body)

    def test_original_sidebar_rows(self):
        with patch.object(session,"sessions_dir",lambda:self.root):
            expected=[Hub.row(SimpleNamespace(controllers={}),s) for s in session.all_sessions() if s["id"]!="outside"]
        state=self.get("/api/state")
        observed=state["no_project"]["sessions"]+sum((p["sessions"] for p in state["projects"]),[])
        exp={r["id"]:r for r in expected if not r["archived"]}
        self.assertEqual(set(r["id"] for r in observed),set(exp))
        for row in observed:
            expected=exp[row["id"]]
            self.assertAlmostEqual(row["updated"],expected["updated"],places=5)
            self.assertEqual({k:v for k,v in row.items() if k!="updated"},{k:v for k,v in expected.items() if k!="updated"})
        self.assertEqual([r["id"] for r in state["no_project"]["sessions"]],["b","a"])
        self.assertEqual(state["no_project"]["archived"],1)
        self.assertEqual([r["id"] for r in state["pinned"]],["b"])
        self.assertFalse(state["ready"])

    def test_full_history_and_rewind_picture_slots(self):
        expected=history(self.a,image_offset=0)
        data=self.get("/api/sessions/a")
        self.assertEqual(data["history"],expected)
        users=[e for e in data["history"] if e["type"]=="user"]
        self.assertEqual([e["pictures"] for e in users],[["0001.png"],[],["0003.png"]])
        self.assertEqual([e.get("n") for e in users],[0,None,1])
        self.assertIn("cut",next(e for e in data["history"] if e["type"]=="assistant" and e["text"]=="cut"))
        # Explicit numeric turns and missing legacy turns must preserve the Python API shape.
        self.assertEqual([e["turn"] for e in data["history"] if e["type"]=="assistant"],[1,None])
        self.assertEqual([e["turn"] for e in data["history"] if e["type"]=="turn_end" and "at" in e],[1,None])
        self.assertIn({"type":"turn_resume","at":11.5},data["history"])
        self.assertEqual(data["state"]["model_calls"],2)

    def test_pagination_and_sent_only_matches_original(self):
        index=HistoryIndex()
        expected=index.page(self.b)
        observed=self.get("/api/sessions/b?history=recent")
        for field in ("history","older","previews"):
            self.assertEqual(observed[field],expected[field])
        cursor=expected["older"]; self.assertIsNotNone(cursor)
        for mode in ("recent","sent"):
            page=index.page(self.b,cursor,sent_only=mode=="sent")
            self.assertEqual(self.get("/api/sessions/b?"+urlencode({"history":mode,"before":cursor})),page)
        self.get("/api/sessions/b?history=recent&before=1:0",expected=409)
        self.get("/api/sessions/b?history=recent&before=bad",expected=400)

    def test_randomized_rewinds_and_legacy_restoration(self):
        for folder in [*self.random_folders,self.legacy]:
            with self.subTest(session=folder.name):
                index=HistoryIndex()
                expected=index.page(folder)
                actual=self.get(f"/api/sessions/{folder.name}?history=recent")
                for field in ("history","older","previews"):
                    self.assertEqual(actual[field],expected[field])
                self.assertEqual(self.get(f"/api/sessions/{folder.name}")["history"],history(folder,image_offset=0))
                if expected["older"]:
                    self.assertEqual(self.get(f"/api/sessions/{folder.name}?"+urlencode({"history":"sent","before":expected["older"]})),index.page(folder,expected["older"],sent_only=True))

    def test_ticket_isolation_and_image_bounds(self):
        a=self.get("/api/sessions/a");ticket=a["asset_ticket"]
        status,raw,h=self.request("/api/sessions/a/images/0001.png?ticket="+ticket,token=False)
        self.assertEqual((status,raw),(200,PNG));self.assertEqual(h["content-type"],"image/png")
        self.get("/api/sessions/b/events?ticket="+ticket,expected=403,token=False)
        self.get("/api/sessions/a/images/../session.json?ticket="+ticket,expected=403,token=False)
        self.get("/api/sessions/a/images/0002.png?ticket="+ticket,expected=404,token=False)
        if os.name!="nt":
            self.get("/api/sessions/a/images/0004.png?ticket="+ticket,expected=400,token=False)
            status,raw,_=self.request("/api/sessions/a/images/0005.png?ticket="+ticket,token=False)
            self.assertEqual(status,400)
            self.assertNotIn(b"SYNTHETIC OUTSIDE MARKER",raw)
        self.get("/api/sessions/a/message",expected=501,method="POST")
        self.get("/api/sessions/symlink",expected=404)
        self.get("/api/sessions/%2e%2e",expected=404)
        self.get("/api/sessions/a/file?path=/etc/passwd",expected=501)

    def test_missing_archive_and_project(self):
        self.assertEqual(self.get("/api/sessions/empty")["history"],[])
        self.assertEqual(self.get("/api/sessions/c")["state"]["archived"],True)
        response=self.get("/api/state?"+urlencode({"cwd":str(self.base/"project")}))
        self.assertEqual([r["id"] for r in response["sessions"]],["d"])


if __name__=="__main__":
    unittest.main(verbosity=2)
