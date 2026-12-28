"""Native Workbench Git endpoints against explicit disposable repositories."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
from urllib.parse import urlencode,urlsplit,parse_qs
from freehand import gitgraph
from contract import BIN
import lab_contract

GIT=shutil.which("git")


class GitLabContract(unittest.TestCase):
    call=lab_contract.LabContract.call
    opening=lab_contract.LabContract.opening
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory(prefix="native-git-lab-")
        self.base=Path(self.temp.name)
        self.root=self.base/"lab";self.repo=self.base/"repo-é";self.repo.mkdir()
        self.home=self.base/"home";self.home.mkdir()
        self.env={"PATH":str(Path(GIT).parent)+":/usr/bin:/bin","HOME":str(self.home),"USERPROFILE":str(self.home),
                  "FREEHAND_HOME":str(self.home),"GIT_CONFIG_NOSYSTEM":"1","GIT_CONFIG_GLOBAL":"/dev/null",
                  "LANG":"C.UTF-8"}
        self.process=None
        self.git("init","-b","main")
    def git(self,*args,repo=None,input=None):
        p=subprocess.run([GIT,"-c","user.name=Author ñ","-c","user.email=fixture@example.invalid",*args],
                         cwd=repo or self.repo,env=self.env,input=input,text=True,capture_output=True,check=True,timeout=12)
        return p.stdout
    def commit(self,text):
        self.git("commit","--allow-empty","-m",text)
        return self.git("rev-parse","HEAD").strip()
    def start(self,repo=None):
        self.process=subprocess.Popen([BIN,"web-lab-git",str(self.root),str(repo or self.repo)],cwd=self.home,
                                      env=self.env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        u=urlsplit(self.process.stdout.readline().strip())
        if u.hostname!="127.0.0.1":self.fail(self.process.stderr.read())
        self.port=u.port;self.token=parse_qs(u.query)["token"][0]
        state=self.call("/api/state")
        self.assertTrue(state["git"])
        self.sid=state["sessions"][0]["id"]
        return self.sid
    def stop(self):
        if self.process:
            if self.process.poll() is None:self.process.terminate()
            self.process.communicate(timeout=5);self.process=None
    def tearDown(self):
        self.stop()
        self.temp.cleanup()
    def graph(self,expected=200,**query):
        return self.call("/api/workbench/git-graph?"+urlencode({"session":self.sid,**query}),expected=expected)
    def digest(self,repo=None):
        root=repo or self.repo
        return {str(p.relative_to(root)):hashlib.sha256(p.read_bytes()).hexdigest() for p in root.rglob("*") if p.is_file() and not p.is_symlink()}
    def assert_parity(self,**query):
        self.assertEqual(self.graph(**query),gitgraph.graph(self.repo,query))

    def test_merge_graph_snapshot_and_ref_labels_exact(self):
        base=self.commit("base")
        self.git("switch","-c","feature")
        feature=self.commit("feature\t<script> 🦀")
        self.git("tag","-a","v1","-m","annotated")
        self.git("tag","-a","v2","v1","-m","nested tag")
        self.git("switch","main")
        other=self.commit("main")
        self.git("merge","--no-ff","feature","-m","merge")
        merge=self.git("rev-parse","HEAD").strip()
        self.git("update-ref","refs/remotes/origin/main",other)
        self.git("symbolic-ref","refs/remotes/origin/HEAD","refs/remotes/origin/main")
        before=self.digest()
        self.start()
        first=self.graph(limit=1);self.assertTrue(first["has_more"]);self.assertEqual(first["commits"][0]["oid"],merge)
        full=self.graph(limit=100,snapshot=first["snapshot"])
        self.assertEqual(full,gitgraph.graph(self.repo,{"limit":100,"snapshot":first["snapshot"]}))
        by_id={c["oid"]:c for c in full["commits"]}
        self.assertEqual(set(by_id),{base,feature,other,merge});self.assertEqual(by_id[merge]["parents"],[other,feature])
        self.assertEqual(by_id[feature]["subject"],"feature\t<script> 🦀")
        self.assertEqual({r["label"] for r in full["refs"]},{"main","feature","v1","v2","origin/main"})
        self.assertEqual(self.digest(),before)
        self.commit("new")
        self.assertEqual(self.graph(expected=409,snapshot=first["snapshot"])["code"],"graph_stale")

    def test_unborn_detached_unmerged_current(self):
        self.start();self.assert_parity()
        base=self.commit("root")
        self.git("switch","-c","feature");feature=self.commit("feature")
        self.git("switch","main")
        self.assertEqual({c["oid"] for c in self.graph(scope="current")["commits"]},{base})
        self.assertEqual({c["oid"] for c in self.graph(scope="all")["commits"]},{base,feature})
        self.git("switch","--detach","HEAD");tip=self.commit("detached")
        self.assertEqual(self.graph(scope="current")["head"],{"oid":tip,"branch":None,"detached":True})
        self.assert_parity(scope="current")

    def test_shallow_clone_snapshot_and_parent_boundary(self):
        self.commit("1");self.commit("2");tip=self.commit("3")
        shallow=self.base/"shallow"
        self.git("clone","--depth","1",self.repo.as_uri(),str(shallow))  # local file only
        self.repo=shallow
        self.start()
        graph=self.graph();self.assertTrue(graph["shallow"])
        self.assertEqual([c["oid"] for c in graph["commits"]],[tip])
        self.assertEqual(graph["commits"][0]["parents"],[])
        self.assert_parity()
        self.git("fetch","--deepen","1",self.base.joinpath("repo-é").as_uri(),"main")
        self.assertEqual(self.graph(expected=409,snapshot=graph["snapshot"])["code"],"graph_stale")

    def test_commit_detail_no_external_diff_hooks_or_repo_writes(self):
        (self.repo/"hello.txt").write_text("first")
        self.git("add","hello.txt");self.git("commit","-m","base")
        (self.repo/"hello.txt").write_text("second")
        self.git("commit","-am","edit")
        tip=self.git("rev-parse","HEAD").strip()
        sentinel=self.base/"unexpected"
        evil=self.base/"evil.sh";evil.write_text("#!/bin/sh\ntouch '"+str(sentinel)+"'\n");evil.chmod(0o755)
        self.git("config","diff.external",str(evil));self.git("config","log.showSignature","true")
        self.git("config","gpg.program",str(evil));self.git("config","core.fsmonitor",str(evil))
        before=self.digest()
        self.start()
        summary=self.call("/api/workbench/git?"+urlencode({"session":self.sid}))
        self.assertTrue(summary["read_only"]);self.assertEqual(summary["head"],tip)
        patch=self.call("/api/workbench/git-commit?"+urlencode({"session":self.sid,"commit":tip[:9]}))
        self.assertIn("+second",patch["patch"]);self.assertFalse(patch["cut"])
        self.assertFalse(sentinel.exists());self.assertEqual(self.digest(),before)

    def test_workspace_header_read_only(self):
        self.commit("base");self.start()
        q=urlencode({"session":self.sid,"pr":"0"})
        summary=self.call("/api/workbench/git-summary?"+q)
        self.assertTrue(summary["read_only"]);self.assertEqual(summary["branch"],"main")
        folder=urlencode({"folder":str(self.repo)})
        self.assertEqual(self.call("/api/workbench/git-summary?"+folder)["head"],summary["head"])
        self.assertEqual(self.call("/api/workbench/scripts?"+folder)["items"],[])
        self.call("/api/workbench/scripts?"+urlencode({"folder":"/etc"}),expected=400)
        self.call("/api/workbench/git-summary?"+q+"&"+folder,expected=400)
        self.call("/api/workbench/git-summary?"+q,auth=False,expected=403)
        self.call("/api/workbench/git-graph?"+folder,expected=400)

    def test_auth_session_scope_and_no_write_routes(self):
        self.commit("base");self.start()
        path="/api/workbench/git-graph?"+urlencode({"session":self.sid})
        self.call(path,auth=False,expected=403)
        self.call(path,headers={"Origin":"https://evil.invalid"},expected=403)
        self.call("/api/workbench/git-graph",expected=400)
        self.call("/api/workbench/git-graph?session=nonexistent",expected=404)
        self.graph(expected=400,scope="--all");self.graph(expected=400,limit="1001");self.graph(expected=400,snapshot="invalid")
        self.graph(expected=400,root="/etc")
        self.call("/api/workbench/git-commit?"+urlencode({"session":self.sid,"commit":"--all"}),expected=400)
        self.call("/api/workbench/git?"+urlencode({"session":self.sid}),{"action":"push"},expected=405)
        self.call("/api/sessions",{"cwd":str(self.base)},expected=501)
        state=self.opening(self.sid)["state"];self.assertEqual(state["cwd"],str(self.repo.resolve()))
        self.assertIn("Read-only Git",state["service"])

    def test_external_metadata_redirect_refused_without_read(self):
        self.commit("base");self.start()
        secret=self.base/"foreign-config";secret.write_text("[user]\nname=outside\n")
        self.git("config","include.path",str(secret))
        self.graph(expected=403)
        self.git("config","--unset","include.path")
        ref=self.repo/".git/refs/heads/main"
        outside=self.base/"foreign-ref";outside.write_text(ref.read_text());ref.unlink();ref.symlink_to(outside)
        self.graph(expected=403)

    def test_missing_unapproved_config_or_workspace_overlap(self):
        self.commit("base")
        p=subprocess.run([BIN,"web-lab-git",str(self.repo/"lab"),str(self.repo)],env=self.env,capture_output=True,text=True,timeout=5)
        self.assertNotEqual(p.returncode,0);self.assertFalse((self.repo/"lab").exists())
        self.start()
        before=self.graph()
        self.stop()
        # Reopening an existing lab for another approved repository creates a distinct binding;
        # the previous session cannot inspect the new repository.
        other=self.base/"other";other.mkdir();self.git("init","-b","main",repo=other)
        old=self.sid;self.start(other)
        self.call("/api/workbench/git-graph?"+urlencode({"session":old}),expected=403)
        state=self.call("/api/state")
        fresh=next(s["id"] for s in state["sessions"] if s["id"]!=old)
        result=self.call("/api/workbench/git-graph?"+urlencode({"session":fresh}))
        self.assertEqual(result["commits"],[]);self.assertNotEqual(before["snapshot"],result["snapshot"])

    def test_pagination_cap_1000(self):
        # One fast-import process avoids a thousand shell invocations.
        source="".join(f"commit refs/heads/main\ncommitter Fixture <fixture@example.invalid> {1700000000+i} +0000\ndata 7\ncommit!\n\n" for i in range(1001))
        self.git("fast-import","--quiet",input=source)
        self.start()
        graph=self.graph(limit=1000)
        self.assertEqual(len(graph["commits"]),1000);self.assertTrue(graph["has_more"]);self.assertTrue(graph["capped"])
        self.assertEqual(graph["limit"],1000)

    def test_replaced_workspace_is_not_inherited_by_old_session(self):
        self.commit("base");self.start();self.graph()
        self.repo.rename(self.base/"old-repo")
        self.repo.mkdir();self.git("init","-b","main");self.commit("new unrelated")
        self.graph(expected=403)

    def test_missing_promisor_object_never_invokes_remote_helper(self):
        tip=self.commit("base")
        sentinel=self.base/"network-called"
        helper=self.base/"remote-helper";helper.write_text("#!/bin/sh\ntouch '"+str(sentinel)+"'\n");helper.chmod(0o755)
        self.git("config","remote.origin.url","ext::"+str(helper))
        self.git("config","remote.origin.promisor","true")
        self.git("config","extensions.partialClone","origin")
        obj=self.repo/".git/objects"/tip[:2]/tip[2:];obj.unlink()
        self.start()
        self.graph(expected=409)
        self.assertFalse(sentinel.exists())

    def test_commit_patch_truncated_and_no_repository_writes(self):
        (self.repo/"large.txt").write_text("abcdef"*85000)
        self.git("add","large.txt");self.git("commit","-m","large")
        tip=self.git("rev-parse","HEAD").strip()
        before=self.digest();self.start()
        patch=self.call("/api/workbench/git-commit?"+urlencode({"session":self.sid,"commit":tip}))
        self.assertTrue(patch["cut"]);self.assertEqual(len(patch["patch"]),400000)
        self.assertEqual(self.digest(),before)

    def test_sha256_if_git_supports_it(self):
        other=self.base/"sha256";other.mkdir()
        try:self.git("init","-b","main","--object-format=sha256",repo=other)
        except subprocess.CalledProcessError:self.skipTest("Git lacks SHA-256 repositories")
        self.repo=other
        tip=self.commit("sha256")
        self.start();graph=self.graph();self.assertEqual(len(tip),64)
        self.assertEqual(graph["commits"][0]["oid"],tip);self.assert_parity()


if __name__=="__main__":unittest.main(verbosity=2)
