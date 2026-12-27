"""Real Git DAG and the authenticated, session-scoped graph endpoint."""
import pytest

from freehand import gitgraph, session
from test_workbench import create, get, git
from test_server import Client


@pytest.fixture()
def client(tmp_path):
    c = Client(tmp_path / 'project')
    session.set_trust(c.hub.cwd, True)
    yield c
    c.close()


def init(root):
    git(root, "init", "-b", "main")


def commit(root, message):
    git(root, "commit", "--allow-empty", "-m", message)
    return git(root, "rev-parse", "HEAD").strip()


def test_graph_merges_paged_labels_and_stale_snapshot(client):
    sid = create(client)
    root = client.hub.cwd
    init(root)
    base = commit(root, "root")
    git(root, "switch", "-c", "feature")
    feature = commit(root, "feature\t<script>")
    git(root, "tag", "-a", "v1", "-m", "annotated")
    git(root, "switch", "main")
    other = commit(root, "main")
    git(root, "merge", "--no-ff", "feature", "-m", "merge")
    merge = git(root, "rev-parse", "HEAD").strip()
    git(root, "update-ref", "refs/remotes/origin/main", other)
    git(root, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
    status, first = get(client, "git-graph", sid, limit=1)
    assert status == 200 and first["has_more"]
    assert first["commits"][0]["oid"] == merge
    status, full = get(client, "git-graph", sid, limit=100, snapshot=first["snapshot"])
    assert status == 200 and not full["has_more"]
    by_id = {c["oid"]: c for c in full["commits"]}
    assert set(by_id) == {base, feature, other, merge}
    assert by_id[merge]["parents"] == [other, feature]
    assert by_id[feature]["subject"] == "feature\t<script>"
    assert by_id[base]["parents"] == []
    assert {"feature", "main", "origin/main", "v1"} == {r["label"] for r in full["refs"]}
    assert next(r for r in full["refs"] if r["label"] == "v1")["oid"] == feature
    assert get(client, "git-graph", sid, scope="current")[0] == 200
    assert get(client, "git-graph", sid, limit=1001)[0] == 400
    assert get(client, "git-graph", sid, scope="--all")[0] == 400
    assert get(client, "git-graph")[0] == 409
    assert client.request(f"/api/workbench/git-graph?session={sid}", token=False)[0] == 403
    commit(root, "change")
    status, stale = get(client, "git-graph", sid, snapshot=first["snapshot"])
    assert status == 409 and stale["code"] == "graph_stale"


def test_empty_unborn_with_other_branch_and_detached_head(tmp_path):
    init(tmp_path)
    assert gitgraph.graph(tmp_path, {})["commits"] == []
    base = commit(tmp_path, "base")
    git(tmp_path, "switch", "--detach", "HEAD")
    tip = commit(tmp_path, "detached")
    git(tmp_path, "branch", "-D", "main")
    graph = gitgraph.graph(tmp_path, {})
    assert graph["head"]["detached"] and graph["head"]["oid"] == tip
    assert [c["oid"] for c in graph["commits"]] == [tip, base]


def test_current_scope_excludes_unmerged_branch(tmp_path):
    init(tmp_path)
    base = commit(tmp_path, "base")
    git(tmp_path, "switch", "-c", "feature")
    feature = commit(tmp_path, "feature")
    git(tmp_path, "switch", "main")
    assert {c["oid"] for c in gitgraph.graph(tmp_path, {})["commits"]} == {feature, base}
    assert {c["oid"] for c in gitgraph.graph(tmp_path, {"scope": "current"})["commits"]} == {base}


def test_no_repo(client):
    assert get(client, "git-graph", create(client))[1] == {"repo": False}


@pytest.mark.parametrize("limit", ["-1", "1.2", "0", "10001"])
def test_invalid_limit(tmp_path, limit):
    init(tmp_path)
    with pytest.raises(gitgraph.WorkbenchError):
        gitgraph.graph(tmp_path, {"limit": limit})
