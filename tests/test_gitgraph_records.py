"""Parity-sensitive Git graph record parsing, including native bridge integration."""
import os

import pytest

from freehand import gitgraph, gitgraph_records
from test_gitgraph import init, commit
from test_workbench import git

OID = "a" * 40


def row(oid=OID, parents="", stamp="123", author="Ana", subject="test"):
    return "\0".join((oid, parents, stamp, author, subject)) + "\0"


@pytest.mark.parametrize("raw,error", [
    ("bad", "Invalid Git history records."),
    (row(oid="z" * 40), "Invalid Git commit data."),
    (row(parents="not-an-id"), "Invalid Git commit data."),
    (row(stamp="+1"), "Invalid Git commit data."),
    (row(stamp="0" * 21), "Invalid Git commit data."),
])
def test_invalid_records_have_exact_error(raw, error):
    assert gitgraph_records.parse_commit_records(raw) == {"error": error}


def test_long_unicode_integer_and_literal_text():
    raw = row(parents="b"*40 + "\x1c" + "c"*64, stamp="-٩٢٢٣٣٧٢٠٣٦٨٥٤٧٧٥٨٠٩",
              author="😀"*501, subject="<script>\t" + "文"*2000)
    commit_row = gitgraph_records.parse_commit_records(raw)["commits"][0]
    assert commit_row == {"oid": OID, "parents": ["b"*40, "c"*64],
                          "time": -9223372036854775809, "author": "😀"*500,
                          "subject": ("<script>\t" + "文"*2000)[:2000]}


def test_git_ref_record_preserves_empty_fields():
    assert gitgraph_records.parse_ref_record(OID+"\tcommit\t\t\trefs/heads/main\t") == {
        "fields": [OID,"commit","","","refs/heads/main",""]}
    assert gitgraph_records.parse_ref_record("x\ty") == {"error":"Invalid Git ref data."}


@pytest.mark.parametrize("bad_command,bad_output,message", [
    ("for-each-ref", "bad", "Invalid Git ref data."),
    ("log", "bad", "Invalid Git history records."),
    ("log", row(oid="x" * 40), "Invalid Git commit data."),
])
def test_malformed_git_output_is_still_conflict(tmp_path, monkeypatch, bad_command, bad_output, message):
    init(tmp_path)
    commit(tmp_path, "base")
    real = gitgraph.read
    def read(root,*args,**kwargs):
        if args[0] == bad_command:
            return bad_output
        return real(root,*args,**kwargs)
    monkeypatch.setattr(gitgraph,"read",read)
    with pytest.raises(gitgraph.WorkbenchError) as ex:
        gitgraph.graph(tmp_path,{})
    assert str(ex.value) == message
    assert ex.value.status == 409 and ex.value.code == "workbench"


def test_shallow_repository_and_timestamp(tmp_path):
    source, shallow = tmp_path / "source", tmp_path / "shallow"
    source.mkdir()
    init(source)
    commit(source,"root")
    tip=commit(source,"tip")
    # file:// makes Git honor --depth for a local clone; no external network.
    git(tmp_path,"clone","--depth=1",source.as_uri(),str(shallow))
    result=gitgraph.graph(shallow,{})
    assert result["shallow"] is True
    assert [c["oid"] for c in result["commits"]] == [tip]
    assert result["commits"][0]["parents"] == []
    assert isinstance(result["commits"][0]["time"],int)


def test_bridge_active_when_strict_mode_requested():
    if os.getenv("RUST_ANYTHING_MODE") == "new":
        assert gitgraph_records.parse_commit_records.__module__.startswith("gitgraph_records_rs")
        assert gitgraph_records.parse_ref_record.__module__.startswith("gitgraph_records_rs")
