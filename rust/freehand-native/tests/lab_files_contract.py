"""Actual native Web Workbench files and attachments. Disposable approved roots only."""
import base64
import http.client
import json
import os
from pathlib import Path
import unittest
from unittest.mock import patch
from urllib.parse import urlencode
from freehand import server, session
from freehand.control import history
import lab_projects_contract

# A valid 1x1 raster PNG. Stored and returned verbatim, never decoded by a model.
PNG=base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwAB/YP9WAAAAABJRU5ErkJggg==")

class FilesContract(unittest.TestCase):
    setUp=lab_projects_contract.ProjectsContract.setUp
    tearDown=lab_projects_contract.ProjectsContract.tearDown
    start=lab_projects_contract.ProjectsContract.start
    stop=lab_projects_contract.ProjectsContract.stop
    query=lab_projects_contract.ProjectsContract.query
    call=lab_projects_contract.ProjectsContract.call
    opening=lab_projects_contract.ProjectsContract.opening
    create=lab_projects_contract.ProjectsContract.create
    send=lab_projects_contract.ProjectsContract.send
    digest=lab_projects_contract.ProjectsContract.digest

    def raw(self,path,expected=200,auth=True,headers=None):
        h={"Authorization":"Bearer "+self.token} if auth else {}
        h.update(headers or {})
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        try:
            c.request("GET",path,headers=h)
            resp=c.getresponse();body=resp.read()
            self.assertEqual(resp.status,expected,body);return dict(resp.getheaders()),body
        finally:c.close()
    def preview(self,sid,path,expected=200):
        return self.call(f"/api/sessions/{sid}/file-preview?"+urlencode({"path":str(path)}),expected=expected)
    def images(self,sid,text,images=None,pictures=None,expected=200):
        body={"text":text,"images":images or []}
        if pictures is not None:body["pictures"]=pictures
        return self.call(f"/api/sessions/{sid}/message",body,expected=expected)

    def test_file_listing_preview_search_parity_and_no_writes(self):
        (self.a/"src").mkdir();(self.a/"src"/"á-code.rs").write_text("fn main() {}\n")
        (self.a/"README.md").write_text("Root\n🌄")
        (self.a/"report.csv").write_text('name,number\n"a,b",2\n"line\nnext",3\n')
        (self.a/"data.tsv").write_text("a\tb\n1\t2\n")
        (self.a/"a.html").write_text("<script>alert(1)</script>")
        a=self.create(self.a)
        before=self.digest(self.a)
        data=self.query("/api/workbench/files",session=a,root="work",path=".")
        self.assertEqual(data["root"],str(self.a));self.assertEqual(data["items"][0]["name"],"src")
        self.assertTrue(data["read_only"])
        child=self.query("/api/workbench/files",session=a,root="work",path=str(self.a/"src"))
        self.assertEqual(child["items"][0]["name"],"á-code.rs")
        for filename in ["README.md","report.csv","data.tsv","src/á-code.rs"]:
            got=self.preview(a,filename);old=server.file_preview(self.a/filename)
            for key in ["kind","size","text","rows","cut"]:
                if key in old:self.assertEqual(got[key],old[key],(filename,key))
            self.assertTrue(got["read_only"]);self.assertFalse(got["can_edit"])
        html=self.preview(a,"a.html");self.assertEqual(html["kind"],"text");self.assertFalse(html["can_browse"])
        self.assertEqual(html["text"],"<script>alert(1)</script>")
        hub=server.Hub.__new__(server.Hub)
        hub._files_in=lambda cwd:["src/á-code.rs","README.md","report.csv","data.tsv","a.html","sentinel.txt"]
        with patch.object(session,"file_search_roots",return_value=[self.a]):
            for q in ["code","read","csv","src/"]:
                self.assertEqual(self.query("/api/files",session=a,q=q)["files"],hub.files(self.a,q,self.a))
        self.assertEqual(self.query("/api/files",cwd=str(self.a),q="read")["files"],["README.md"])
        headers,body=self.raw(f"/api/sessions/{a}/download?"+urlencode({"path":"src/á-code.rs"}))
        self.assertEqual(body,(self.a/"src"/"á-code.rs").read_bytes())
        self.assertIn("attachment",headers["content-disposition"])
        self.assertEqual(self.digest(self.a),before)

    def test_denies_traversal_secret_symlinks_hardlinks_special_and_cross_project(self):
        (self.a/".env").write_text("secret=hidden")
        (self.a/"auth.json").write_text("secret")
        (self.a/"local.pem").write_text("secret")
        (self.a/".git").mkdir();(self.a/".git"/"config").write_text("secret")
        (self.a/"link").symlink_to(self.external/"sentinel.txt")
        (self.a/"linked_dir").symlink_to(self.external,target_is_directory=True)
        os.link(self.external/"sentinel.txt",self.a/"hard")
        os.mkfifo(self.a/"pipe")
        a=self.create(self.a);b=self.create(self.b)
        rows=self.query("/api/workbench/files",session=a,root="work",path=".")["items"]
        self.assertEqual([r["name"] for r in rows],["sentinel.txt"])
        self.assertEqual(self.query("/api/files",session=a,q="")["files"],["sentinel.txt"])
        for path in [".env","auth.json","local.pem",".git/config","link","linked_dir/sentinel.txt","hard","pipe","../unapproved/sentinel.txt",str(self.b/"sentinel.txt"),"file:///etc/passwd","x/../sentinel.txt"]:
            self.preview(a,path,expected=403)
        self.assertEqual(self.preview(b,"sentinel.txt")["text"],(self.b/"sentinel.txt").read_text())
        self.call("/api/files?"+urlencode({"cwd":str(self.external),"q":""}),expected=403)
        self.call("/api/workbench/files?"+urlencode({"session":a,"cwd":str(self.b),"path":"."}),expected=400)
        self.call(f"/api/sessions/{a}/file-action",{"path":"sentinel.txt","action":"open"},expected=501)

    def test_raster_download_and_ticket_scope(self):
        (self.a/"image.png").write_bytes(PNG)
        (self.a/"bogus.png").write_bytes(b"<html>not a raster</html>")
        (self.a/"large.txt").write_bytes(b"x"*2_000_001)
        (self.a/"binary.dat").write_bytes(b"\x00\xff")
        a=self.create(self.a);b=self.create(self.b)
        self.assertEqual(self.preview(a,"image.png")["kind"],"image")
        self.preview(a,"bogus.png",expected=415)
        self.preview(a,"binary.dat",expected=415)
        self.preview(a,"large.txt",expected=413)
        ticket=self.opening(a)["asset_ticket"]
        headers,body=self.raw(f"/api/sessions/{a}/file?"+urlencode({"path":"image.png","ticket":ticket}),auth=False)
        self.assertEqual(body,PNG);self.assertEqual(headers["content-type"],"image/png")
        self.assertEqual(headers["x-content-type-options"],"nosniff")
        self.raw(f"/api/sessions/{b}/file?"+urlencode({"path":"image.png","ticket":ticket}),expected=403,auth=False)
        self.raw(f"/api/sessions/{a}/download?"+urlencode({"path":"image.png","ticket":ticket}),expected=403,auth=False)
        self.raw(f"/api/sessions/{a}/file?"+urlencode({"path":"bogus.png","ticket":ticket}),expected=415,auth=False)

    def test_image_attachments_sse_restart_reuse_and_original_history(self):
        a=self.create(self.a);b=self.create(self.b)
        self.assertEqual(self.call("/api/state")["image_max_bytes"],4_000_000)
        ticket=self.opening(a)["asset_ticket"]
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        c.request("GET",f"/api/sessions/{a}/events?after=0&ticket={ticket}");stream=c.getresponse()
        def event():
            self.assertTrue(stream.readline().startswith(b"id: "))
            data=json.loads(stream.readline()[6:]);stream.readline();return data
        self.assertEqual(event()["type"],"hello")
        img={"name":"one.png","data":base64.b64encode(PNG).decode()}
        self.images(a,"",[img])
        events=[event() for _ in range(4)]
        self.assertEqual(events[0]["pictures"],["0001.png"]);self.assertEqual(events[0]["text"],"(see the image)")
        self.assertEqual(events[-1]["state"]["model_calls"],0)
        c.close()
        self.images(a,"same image",pictures=["0001.png"])
        opened=self.opening(a);self.assertEqual(opened["seq"],8)
        images=[e for e in opened["history"] if e["type"]=="user"]
        self.assertEqual([e["pictures"] for e in images],[["0001.png"],["0002.png"]])
        self.assertEqual(opened["history"],history(self.root/"sessions"/a,image_offset=0))
        self.stop();self.start()
        reopened=self.opening(a);self.assertEqual(opened["history"],reopened["history"])
        self.assertEqual(reopened["seq"],8);self.assertEqual(reopened["state"]["model_calls"],0)
        headers,actual=self.raw(f"/api/sessions/{a}/images/0002.png?"+urlencode({"ticket":reopened["asset_ticket"]}),auth=False)
        self.assertEqual(actual,PNG);self.assertEqual(headers["content-type"],"image/png")
        rows=self.query("/api/workbench/files",session=a,root="session",path=".")["items"]
        self.assertEqual([r["name"] for r in rows],["0001.png","0002.png"])
        self.preview(b,str(self.root/"sessions"/a/"images"/"0001.png"),expected=403)
        self.images(b,"cross session",pictures=["0001.png"],expected=404)
        self.images(a,"invalid",[{"name":"bad.png","data":"not/base64"}],expected=400)
        self.images(a,"invalid",[{"name":"bad.png","data":base64.b64encode(b"<html>").decode()}],expected=400)
        self.images(a,"too many",[img]*5,expected=400)
        self.assertEqual(self.opening(a)["seq"],8)
        self.assertEqual(len(list((self.root/"sessions"/a/"images").iterdir())),2)

    def test_replaced_root_does_not_leak_and_old_attachment_remains_private(self):
        a=self.create(self.a)
        self.images(a,"one",[{"name":"one.png","data":base64.b64encode(PNG).decode()}])
        self.a.rename(self.a.with_name("original"));self.a.mkdir()
        (self.a/"new.txt").write_text("replacement")
        self.preview(a,"new.txt",expected=403)
        self.call("/api/workbench/files?"+urlencode({"session":a,"root":"work","path":"."}),expected=403)
        self.assertEqual(self.raw(f"/api/sessions/{a}/images/0001.png")[1],PNG)
        self.assertEqual(self.opening(a)["seq"],4)
        self.stop();self.start([self.b,self.c])
        self.preview(a,"new.txt",expected=403)
        self.assertEqual(self.raw(f"/api/sessions/{a}/images/0001.png")[1],PNG)

if __name__=="__main__":unittest.main(verbosity=2)
