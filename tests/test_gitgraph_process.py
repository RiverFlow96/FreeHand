"""Actual Git command and error parity against the original bounded Python process."""
import errno
import os
import subprocess
from freehand import gitgraph
from test_gitgraph import init, commit
import pytest


def test_native_and_python_git_reads_match(tmp_path, monkeypatch):
    if os.getenv("RUST_ANYTHING_MODE") == "new":
        assert gitgraph._read_native is not None
    root = tmp_path / "work space é"
    root.mkdir()
    init(root)
    oid = commit(root, "feature\t中文")
    monkeypatch.setenv("GIT_DIR", str(tmp_path / "wrong"))
    monkeypatch.setenv("GIT_WORK_TREE", str(tmp_path / "wrong"))
    monkeypatch.setenv("GIT_REPLACE_REF_BASE", "bad")
    calls = [
        (("rev-parse", "--verify", "HEAD"), b"", True),
        (("symbolic-ref", "--short", "HEAD"), b"", True),
        (("rev-parse", "--is-shallow-repository"), b"", False),
        (("for-each-ref", "--format=%(objectname)%09%(objecttype)%09%(*objectname)%09%(*objecttype)%09%(refname)%09%(symref)", "refs/heads", "refs/remotes", "refs/tags"), b"", False),
        (("log", "--no-color", "--no-notes", "--no-decorate", "--topo-order", "--max-count=2", "-z",
          "--format=%H%x00%P%x00%ct%x00%an%x00%s", "--stdin", "--"), (oid+"\n").encode(), False),
    ]
    for args, stdin, optional in calls:
        assert gitgraph.read(root, *args, stdin=stdin, optional=optional) == gitgraph._read_python(root, *args, stdin=stdin, optional=optional)


@pytest.mark.parametrize("exists,optional", [(True,False),(True,True),(False,False),(False,True)])
def test_git_read_errors_keep_status(tmp_path, exists, optional):
    root=tmp_path / "missing"
    if exists:
        root.mkdir()
    def capture(fn):
        try:
            return ("value",fn(root,"rev-parse","--verify","HEAD",optional=optional))
        except gitgraph.WorkbenchError as error:
            return ("error",str(error),error.status,error.code)
    assert capture(gitgraph.read) == capture(gitgraph._read_python)


@pytest.mark.skipif(os.name != "posix", reason="Unix surrogateescape filename")
def test_real_git_repository_with_non_utf8_directory(tmp_path):
    root=tmp_path / os.fsdecode(b"fixture-\xff")
    try:
        root.mkdir()
    except OSError as exc:
        if exc.errno == errno.EILSEQ:
            pytest.skip("Filesystem rejects non-UTF-8 names")
        raise
    subprocess.run(["git","init","-b","main"],cwd=root,check=True,capture_output=True)
    oid=commit(root,"unusual filename")
    graph=gitgraph.graph(root,{})
    assert graph["head"]["oid"] == oid
    assert graph["commits"][0]["subject"] == "unusual filename"
    assert len(graph["snapshot"]) == 64
