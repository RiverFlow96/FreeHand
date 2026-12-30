"""Exercise the writable native lab as a CLI and HTTP/SSE server, independently.
Only synthetic conversations and isolated dirs; no provider auth or network requests.
"""
from __future__ import annotations
import base64
import concurrent.futures
import random
import struct
import zlib
import hashlib
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from urllib.parse import urlsplit, parse_qs, urlencode
from contract import BIN
from freehand import session
from freehand.control import history


class LabContract(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(prefix="freehand-lab-contract-")
        self.root=Path(self.temp.name)/"lab"
        self.home=Path(self.temp.name)/"home";self.home.mkdir()
        self.env={**os.environ,"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":""}
        self.start()

    def start(self):
        self.process=subprocess.Popen([BIN,"web-lab",str(self.root)],cwd=self.home,env=self.env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        u=urlsplit(self.process.stdout.readline().strip())
        assert u.hostname=="127.0.0.1",self.process.stderr.read()
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]

    def stop(self):
        self.process.terminate();self.process.communicate(timeout=5)

    def tearDown(self):
        self.stop()
        self.assertEqual(list(self.home.iterdir()),[])
        self.temp.cleanup()

    def call(self,path,body=None,expected=200,headers=None,auth=True):
        h={"Authorization":"Bearer "+self.token} if auth else {}
        if body is not None:h["Content-Type"]="application/json"
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request("POST" if body is not None else "GET",path,body=json.dumps(body) if body is not None else None,headers=h)
            r=c.getresponse();raw=r.read()
            self.assertEqual(r.status,expected,raw)
            return json.loads(raw)
        finally:c.close()

    def create(self):
        return self.call("/api/sessions",{"no_project":True})["id"]

    def opening(self,sid):
        return self.call(f"/api/sessions/{sid}?history=recent")

    def send(self,sid,msg,**kw):
        return self.call(f"/api/sessions/{sid}/message",{"text":msg,"mode":"steer"},**kw)

    def test_create_send_stream_and_restart(self):
        self.assertTrue(self.call("/api/state")["ready"])
        sid=self.create()
        before=self.opening(sid)
        self.assertEqual(before["history"],[])
        self.assertEqual(before["seq"],0)
        stream=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        stream.request("GET",f"/api/sessions/{sid}/events?after=0&ticket={before['asset_ticket']}")
        r=stream.getresponse();self.assertEqual(r.status,200)
        def event():
            event_id=r.readline().decode().strip()
            self.assertTrue(event_id.startswith("id: "),event_id)
            line=r.readline();self.assertTrue(line.startswith(b"data: "),line)
            self.assertEqual(r.readline(),b"\n")
            data=json.loads(line[6:])
            self.assertEqual(int(event_id[4:]),data["seq"])
            return data
        self.assertEqual(event()["type"],"hello")
        message="Hello 🌄"
        self.assertEqual(self.send(sid,message)["result"],"started")
        events=[event() for _ in range(4)]
        self.assertEqual([e["type"] for e in events],["user","text","turn_end","idle"])
        self.assertEqual(events[1]["delta"],"Offline fixture response: "+message)
        self.assertEqual(events[2]["state"]["model_calls"],0)
        stream.close()
        self.send(sid,"Second")
        original=self.opening(sid)
        folder=self.root/"sessions"/sid
        self.assertEqual(original["history"],history(folder,image_offset=0))
        self.assertEqual(session.info(folder)["title"],message)
        self.assertEqual(session.info(folder)["turns"],2)
        raw=(folder/"transcript.json").read_bytes()
        self.assertEqual(raw,(folder/".state/transcript.last_good.json").read_bytes())
        self.assertEqual(json.loads((folder/".state/meta.json").read_text())["transcript_sha"],hashlib.sha256(raw).hexdigest())
        self.stop();self.start()
        reopened=self.opening(sid)
        self.assertEqual(reopened["history"],original["history"])
        self.assertEqual(reopened["seq"],8)
        self.assertEqual(self.call("/api/state")["no_project"]["sessions"][0]["id"],sid)
        # After a process restart stale SSE sequence causes replacement snapshot, not duplicate text.
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        c.request("GET",f"/api/sessions/{sid}/events?after=4&ticket={reopened['asset_ticket']}")
        r=c.getresponse()
        r.readline();hello=json.loads(r.readline()[6:])
        self.assertFalse(hello["resumed"]);self.assertEqual(hello["snapshot"]["history"],reopened["history"])
        c.close()

    def test_os_lock_interop_and_auth_scope(self):
        sid=self.create();other=self.create()
        if os.name=="posix":
            import fcntl
            lock=self.root/"sessions"/sid/".state/session.lock"
            with lock.open("w") as f:
                fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)
                self.send(sid,"blocked",expected=409)
            self.send(sid,"accepted")
        self.call(f"/api/sessions/{sid}/message",{"text":"forbidden"},expected=403,auth=False)
        self.call(f"/api/sessions/{sid}/message",{"text":"forbidden"},expected=403,headers={"Origin":"https://unsafe.example"})
        ticket=self.opening(sid)["asset_ticket"]
        self.call(f"/api/sessions/{other}/events?ticket={ticket}",expected=403,auth=False)
        self.call(f"/api/sessions/{sid}/shell",{"command":"anything"},expected=501)
        self.call(f"/api/sessions/{sid}/message",{"text":"unsafe","images":[{"data":"a"}]},expected=501)
        self.call("/api/sessions",{"cwd":"/etc"},expected=501)
        self.assertNotIn("forbidden",json.dumps(self.opening(sid)))

    def test_concurrent_turns_and_ui_revisions(self):
        sid=self.create()
        messages=[f"parallel {i}" for i in range(12)]
        with concurrent.futures.ThreadPoolExecutor(max_workers=6) as ex:
            list(ex.map(lambda s:self.send(sid,s),messages))
        data=self.opening(sid)
        users=[e["text"] for e in data["history"] if e["type"]=="user"]
        self.assertCountEqual(users,messages)
        self.assertEqual(len(users),12)
        base={"client":"tab1","seq":2,"changes":{"freehand.drafts":{"a":"new","b":"first"}}}
        self.call("/api/workbench/state",base)
        self.call("/api/workbench/state",{"client":"tab1","seq":1,"changes":{"freehand.drafts":{"a":"old"}}})
        self.call("/api/workbench/state",{"client":"tab2","seq":1,"changes":{"freehand.drafts":{"c":"other"}}})
        self.call("/api/workbench/state",{"client":"tab1","seq":3,"changes":{"freehand.drafts":{"b":None}}})
        data=json.loads((self.root/"ui.json").read_text())["values"]
        self.assertEqual(json.loads(data["freehand.drafts"]),{"a":"new","c":"other"})
        self.stop();self.start()
        self.assertEqual(json.loads((self.root/"ui.json").read_text())["values"],data)

    def test_large_image_draft_persists_through_restart(self):
        def chunk(kind,data):
            return struct.pack(">I",len(data))+kind+data+struct.pack(">I",zlib.crc32(kind+data))
        w=h=700; rand=random.Random(42)
        pixels=b"".join(b"\0"+rand.randbytes(w*3) for _ in range(h))
        png=(b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",w,h,8,2,0,0,0))
             +chunk(b"IDAT",zlib.compress(pixels))+chunk(b"IEND",b""))
        self.assertGreater(len(png),1_000_000)
        sid=self.create(); data=base64.b64encode(png).decode()
        draft={sid:[{"name":"sample.png","mime":"image/png","size":len(png),"data":data}]}
        self.call("/api/workbench/state",{"client":"tab","seq":1,"changes":{"freehand.draftImages":draft}})
        self.stop();self.start()
        self.assertEqual(json.loads(json.loads((self.root/"ui.json").read_text())["values"]["freehand.draftImages"]),draft)

    def test_ticket_reuse_and_renewal_keep_scope(self):
        sid=self.create(); other=self.create()
        held=self.opening(sid)["asset_ticket"]
        for _ in range(130):
            self.assertEqual(self.opening(sid)["asset_ticket"],held)
        renewed=self.call("/api/ticket?"+urlencode({"scope":f"/api/sessions/{sid}/","held":held}))
        self.assertEqual(renewed["ticket"],held)
        other_ticket=self.call("/api/ticket?"+urlencode({"scope":f"/api/sessions/{other}/","held":held}))
        self.assertNotEqual(other_ticket["ticket"],held)
        self.call(f"/api/sessions/{other}/events?ticket="+held,expected=403,auth=False)

    def test_mixed_revision_formats_cannot_restore_stale_data(self):
        def save(seq,value,client="tab"):
            self.call("/api/workbench/state",{"client":client,"seq":seq,"changes":{"freehand.drafts":value}})
        def current():
            return json.loads((self.root/"ui.json").read_text())["values"].get("freehand.drafts")
        save(2,{"a":"new"})
        save(1,'{"a":"stale"}')
        self.assertEqual(json.loads(current()),{"a":"new"})
        save(3,None)
        save(2,{"b":"stale-new-entry"})
        self.assertIsNone(current())
        save(1,{"c":"other-client"},client="other")
        self.assertEqual(json.loads(current()),{"c":"other-client"})

    def test_unsafe_directory_is_rejected_without_changes(self):
        dest=Path(self.temp.name)/"other"
        dest.mkdir();(dest/"marker").write_text("keep")
        proc=subprocess.run([BIN,"web-lab",str(dest)],cwd=self.home,env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(proc.returncode,0)
        self.assertEqual(sorted(p.name for p in dest.iterdir()),["marker"])
        lock=subprocess.run([BIN,"web-lab",str(self.root)],cwd=self.home,env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(lock.returncode,0)


if __name__=="__main__":
    unittest.main(verbosity=2)
