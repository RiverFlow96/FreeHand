"""Actual native HTTP and SSE project/session manager, no real provider or project writes."""
from pathlib import Path
import hashlib
import http.client
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import urlencode, urlsplit, parse_qs
from freehand import server, session
from contract import BIN
import lab_contract

class ProjectsContract(unittest.TestCase):
    call=lab_contract.LabContract.call
    opening=lab_contract.LabContract.opening
    send=lab_contract.LabContract.send

    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(prefix="native-projects-")
        base=Path(self.temp.name); self.root=base/"lab";self.home=base/"home";self.home.mkdir()
        self.a=base/"one"/"project";self.b=base/"two"/"project";self.c=base/"other";self.external=base/"unapproved"
        for p in [self.a,self.b,self.c,self.external]:
            p.mkdir(parents=True);(p/"sentinel.txt").write_text("untouched "+str(p))
        self.env={**os.environ,"HOME":str(self.home),"USERPROFILE":str(self.home),"FREEHAND_HOME":str(self.home),"PATH":""}
        self.process=None;self.start()

    def start(self,roots=None):
        self.process=subprocess.Popen([BIN,"web-lab-projects",str(self.root),*map(str,roots or [self.a,self.b,self.c])],env=self.env,cwd=self.home,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        url=urlsplit(self.process.stdout.readline().strip())
        self.assertEqual(url.hostname,"127.0.0.1",self.process.stderr.read() if not url.hostname else "")
        self.port=url.port;self.token=parse_qs(url.query)["token"][0]

    def stop(self):
        if self.process:self.process.terminate();self.process.communicate(timeout=5);self.process=None

    def tearDown(self):
        self.stop();self.assertEqual(list(self.home.iterdir()),[]);self.temp.cleanup()

    def query(self,endpoint,**q):return self.call(endpoint+"?"+urlencode(q))
    def create(self,p=None):
        return self.call("/api/sessions",{"cwd":str(p)} if p else {"project":None})["id"]
    def project(self,p,remove=False):return self.call("/api/projects",{"path":str(p),"remove":remove})
    def digest(self,p):return {str(x.relative_to(p)):hashlib.sha256(x.read_bytes()).hexdigest() for x in p.rglob("*") if x.is_file()}

    def test_project_approval_and_creation_no_project_writes(self):
        before=[self.digest(p) for p in [self.a,self.b,self.c,self.external]]
        state=self.call("/api/state");self.assertTrue(state["native_projects"]);self.assertEqual(state["projects"],[])
        self.assertEqual({i["path"] for i in self.call("/api/projects")["items"]},{str(self.a),str(self.b),str(self.c)})
        self.project(self.a);self.project(self.b)
        a=self.create(self.a);b=self.create(self.b);c=self.create()
        for sid,root in [(a,self.a),(b,self.b),(c,None)]:
            self.send(sid,"session "+sid);opened=self.opening(sid)["state"]
            self.assertEqual(opened["project"],str(root) if root else None);self.assertEqual(opened["model_calls"],0)
        data=self.query("/api/state",cwd=str(self.a))
        self.assertEqual(data["cwd"],str(self.a));self.assertEqual([r["id"] for r in data["sessions"]],[a])
        self.assertEqual({p["name"] for p in data["projects"]},{"one/project","two/project"})
        self.assertEqual([self.digest(p) for p in [self.a,self.b,self.c,self.external]],before)
        self.call("/api/sessions",{"cwd":str(self.external)},expected=403)
        self.call("/api/projects",{"path":str(self.external)},expected=403)
        self.call("/api/sessions",{"cwd":str(self.a)+"/../project"},expected=403)
        self.call("/api/sessions",{"cwd":str(self.a),"worktree":{"branch":"no"}},expected=400)
        self.call("/api/sessions",{"cwd":str(self.a),"project":None},expected=400)
        self.call(f"/api/sessions/{a}/shell",{"command":"touch danger"},expected=501)

    def test_original_sidebar_project_projection_and_hidden_restart(self):
        a=self.create(self.a);self.send(a,"first")
        b=self.create(self.b);self.send(b,"second")
        self.project(self.c)
        self.call(f"/api/sessions/{a}/flag",{"name":"pinned","on":True})
        self.project(self.b,True)
        saved=json.loads((self.root/"projects.json").read_text())
        records=[session.info(self.root/"sessions"/sid) for sid in [b,a]]
        # Run the original method directly with the same records and saved UI settings.
        hub=server.Hub.__new__(server.Hub);hub.controllers={}
        with patch.object(session,"load_settings",return_value={"web_projects":saved}):
            expected=hub.projects(None,found=records)
        got=self.call("/api/state")["projects"]
        slim=lambda rows:[(r["path"],r["name"],r["count"],r["archived"],[s["id"] for s in r["sessions"]]) for r in rows]
        self.assertEqual(slim(got),slim(expected))
        self.assertEqual(self.call("/api/state")["pinned"][0]["id"],a)
        self.assertEqual(self.opening(b)["state"]["project"],str(self.b))
        self.stop();self.start()
        self.assertEqual(slim(self.call("/api/state")["projects"]),slim(got))
        self.assertEqual(self.query("/api/state",cwd=str(self.b))["cwd"],str(self.b))
        self.create(self.b)
        self.assertIn(str(self.b),[p["path"] for p in self.call("/api/state")["projects"]])

    def test_rename_pin_archive_search_and_sse_sequence(self):
        a=self.create(self.a);b=self.create(self.a)
        self.send(a,"The parser lives in SRC/Zebra.py")
        initial=self.opening(a);self.assertEqual(initial["seq"],4)
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        c.request("GET",f"/api/sessions/{a}/events?after=4&ticket={initial['asset_ticket']}")
        stream=c.getresponse();self.assertEqual(stream.status,200)
        def event():
            line=stream.readline().decode().strip();self.assertTrue(line.startswith("id: "),line)
            obj=json.loads(stream.readline()[6:]);self.assertEqual(stream.readline(),b"\n");self.assertEqual(int(line[4:]),obj["seq"]);return obj
        self.assertEqual(event()["type"],"hello")
        self.call(f"/api/sessions/{a}/title",{"title":"Árbol 🦀"})
        ev=event();self.assertEqual((ev["type"],ev["title"],ev["seq"]),("title","Árbol 🦀",5))
        self.call(f"/api/sessions/{a}/flag",{"name":"pinned","on":True})
        self.assertTrue(event()["state"]["pinned"])
        self.assertEqual(self.query("/api/sidebar",kind="sessions",path=str(self.a))["rows"][0]["id"],a)
        self.call(f"/api/sessions/{a}/flag",{"name":"archived","on":True});ev=event()
        self.assertTrue(ev["state"]["archived"]);self.assertFalse(ev["state"]["pinned"]);self.assertEqual(ev["seq"],7)
        self.assertEqual([r["id"] for r in self.query("/api/archived",path=str(self.a))["hits"]],[a])
        self.assertEqual([r["id"] for r in self.query("/api/search",q="zebra.py")["hits"]],[a])
        self.assertFalse(self.query("/api/state",cwd=str(self.a))["pinned"])
        self.call(f"/api/sessions/{a}/flag",{"name":"pinned","on":True},expected=400)
        self.call(f"/api/sessions/{a}/flag",{"name":"archived","on":False});self.assertEqual(event()["seq"],8)
        self.send(a,"next");self.assertEqual([event()["seq"] for _ in range(4)],[9,10,11,12])
        c.close();self.stop();self.start()
        opened=self.opening(a);self.assertEqual(opened["seq"],12);self.assertEqual(opened["state"]["title"],"Árbol 🦀")
        self.assertEqual(self.query("/api/sidebar",kind="sessions",path=str(self.a),q="árbol")["matches"],1)
        self.assertEqual(self.query("/api/sidebar",kind="sessions",path=str(self.a),offset=1)["total"],2)
        self.assertNotEqual(a,b)

    def test_trash_restore_and_conflicts(self):
        a=self.create(self.a);self.send(a,"do not lose this")
        data=self.opening(a);before=self.digest(self.a)
        self.call(f"/api/sessions/{a}/delete",{})
        self.call(f"/api/sessions/{a}",expected=404)
        self.assertEqual(self.call("/api/workbench/trash")["items"][0]["id"],a)
        self.assertFalse(self.call("/api/workbench/trash")["can_purge"])
        self.stop();self.start()
        self.call("/api/workbench/restore",{"id":a})
        restored=self.opening(a);self.assertEqual(restored["history"],data["history"]);self.assertEqual(restored["seq"],data["seq"]+1)
        self.assertEqual(self.call("/api/workbench/trash")["items"],[])
        self.assertEqual(self.digest(self.a),before)
        self.call("/api/workbench/restore",{"id":"../"},expected=400)
        self.call("/api/workbench/purge",{"id":a},expected=501)

    def test_root_replaced_and_revoked_never_get_new_session_access(self):
        a=self.create(self.a);self.send(a,"before")
        self.a.rename(self.a.with_name("old"));self.a.mkdir()
        self.call("/api/sessions",{"cwd":str(self.a)},expected=403)
        self.send(a,"no access",expected=403)
        self.assertFalse(next(p for p in self.call("/api/projects")["items"] if p["path"]==str(self.a))["available"])
        self.assertEqual(self.opening(a)["seq"],4)
        self.stop();self.start([self.b,self.c])
        self.send(a,"revoked",expected=403)
        self.assertTrue(next(p for p in self.call("/api/state")["projects"] if p["path"]==str(self.a))["missing"])
        self.assertEqual(self.opening(a)["state"]["project"],str(self.a))
        self.stop();self.start()
        self.send(a,"replacement binding",expected=403)
        new=self.create(self.a);self.send(new,"new approved identity")

    @unittest.skipUnless(shutil.which("git"), "Git executable required")
    def test_two_project_git_graphs_and_no_project(self):
        self.stop()
        git=shutil.which("git")
        self.env["PATH"]=str(Path(git).parent)+":/usr/bin:/bin"
        def run(p,*args):
            return subprocess.run([git,"-c","user.name=Fixture","-c","user.email=fixture@example.invalid",*args],cwd=p,env=self.env,check=True,capture_output=True,text=True).stdout
        for p,name in [(self.a,"Alpha only"),(self.b,"Beta only")]:
            run(p,"init","-b","main");run(p,"add","sentinel.txt");run(p,"commit","-m",name)
        before=[self.digest(p) for p in [self.a,self.b,self.c]]
        self.start()
        a=self.create(self.a);b=self.create(self.b);loose=self.create();plain=self.create(self.c)
        for sid,repo,title in [(a,self.a,"Alpha only"),(b,self.b,"Beta only")]:
            obj=self.query("/api/workbench/git-graph",session=sid)
            self.assertEqual([c["subject"] for c in obj["commits"]],[title])
            self.assertEqual(obj,self.query("/api/workbench/git-graph",folder=str(repo)))
            self.assertTrue(self.query("/api/workbench/git-summary",session=sid)["read_only"])
        self.assertFalse(self.query("/api/workbench/git",session=loose)["repo"])
        self.assertFalse(self.query("/api/workbench/git",session=plain)["repo"])
        self.call("/api/workbench/git-graph?"+urlencode({"session":a,"folder":str(self.b)}),expected=400)
        self.call("/api/workbench/git-graph?"+urlencode({"folder":str(self.external)}),expected=403)
        self.call("/api/workbench/git",{"session":a,"action":"commit"},expected=405)
        self.assertEqual([self.digest(p) for p in [self.a,self.b,self.c]],before)

    def test_auth_metadata_and_project_input_validation(self):
        a=self.create(self.a)
        for path in ["/api/projects","/api/sidebar?kind=projects","/api/search?q=hello","/api/archived?no_project=1","/api/workbench/trash"]:
            self.call(path,auth=False,expected=403)
        self.call(f"/api/sessions/{a}/title",{"title":"no"},auth=False,expected=403)
        self.call(f"/api/sessions/{a}/title",{"title":"x"*201},expected=400)
        self.call(f"/api/sessions/{a}/flag",{"name":"cwd","on":True},expected=400)
        self.call(f"/api/sessions/{a}/flag",{"name":"pinned","on":"true"},expected=400)
        self.call("/api/projects",{"path":str(self.a)},headers={"Origin":"https://example.invalid"},expected=403)
        self.call("/api/state?cwd="+str(self.external),expected=403)
        self.assertEqual(self.opening(a)["seq"],0)

    def test_start_refuses_overlapping_lab_and_unmarked_store(self):
        other=self.a/"lab"
        p=subprocess.run([BIN,"web-lab-projects",str(other),str(self.a)],env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(p.returncode,0);self.assertFalse(other.exists())
        bad=self.root.parent/"unmarked";bad.mkdir(mode=0o700);(bad/"keep").write_text("safe")
        p=subprocess.run([BIN,"web-lab-projects",str(bad),str(self.b)],env=self.env,capture_output=True,timeout=5)
        self.assertNotEqual(p.returncode,0);self.assertEqual((bad/"keep").read_text(),"safe")

if __name__=="__main__":unittest.main(verbosity=2)
