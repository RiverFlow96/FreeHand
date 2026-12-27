"""Native history compatibility with existing sessions and journal forks."""
import json
import os

import pytest
from freehand import session, session_history, session_storage


@pytest.mark.parametrize("wrapped",[True,False])
def test_transcript_formats_and_title(tmp_path,wrapped):
    items=[None,{"role":"assistant","content":"skip"},
           {"role":"user","content":[{"text":"<context>private</context>\nHello 😀 user"},{"type":"image"}]},
           {"role":"user","content":"second"}]
    (tmp_path/"transcript.json").write_text(json.dumps({"items":items} if wrapped else items))
    assert session._transcript_items(tmp_path)==items[1:]
    assert session.first_user_text(tmp_path)=="Hello 😀 user"
    assert session.clip_title("文😀"*50,80)=="文😀"*39+"文…"
    if os.getenv("RUST_ANYTHING_MODE")=="new":
        assert session_history.transcript_items.__module__.startswith("session_history_rs")
        assert session_history.first_user_title.__module__.startswith("session_history_rs")
        assert session_history.journal_prefix.__module__.startswith("session_history_rs")
        assert session_storage._write_native is not None


@pytest.mark.parametrize("raw,expected", [
    (b"",None),(b"partial",None),(b'{"a":1}\n',b'{"a":1}\n'),
    (b'{"a":1}\n{"unfinished":',b'{"a":1}\n'),(b'bad\xff\nabc\x00',b'bad\xff\n'),
    (b'{}\r\npartial',b'{}\r\n'),
])
def test_fork_copies_complete_journal_records(tmp_path,raw,expected):
    source=tmp_path/"source"
    dest=tmp_path/"fork"
    (source/"log").mkdir(parents=True)
    dest.mkdir()
    original=source/"log"/"journal.jsonl"
    original.write_bytes(raw)
    session.copy_journal(source,dest)
    target=dest/"log"/"journal.jsonl"
    if expected is None:
        assert not target.exists()
    else:
        assert target.read_bytes()==expected
        with target.open("ab") as f:
            f.write(b'{"new":true}\n')
        assert target.read_bytes()==expected+b'{"new":true}\n'
    assert original.read_bytes()==raw


def test_native_title_legacy_invalid_unicode():
    assert session.clip_title("\udcff" + "a"*100, 4)=="\udcffa"+"a…"
    assert session_history.first_user_title([{"role":"user","content":"hidden</context>\nfirst\u2028second"}])=="first"


def test_runtime_transcript_bytes_and_last_good(tmp_path, monkeypatch):
    from freehand.runtime.agent import Agent, write_json, sha
    if os.getenv("RUST_ANYTHING_MODE") == "new":
        assert session_storage._write_native is not None
    dest=tmp_path/"data.json"
    data={"items":[{"role":"user","content":"文😀"}]}
    expected=(json.dumps(data,indent=1,ensure_ascii=False)+"\n").encode()
    writes=[]
    original=session_storage.write_bytes
    def spy(path,raw):
        writes.append((path.name,raw))
        return original(path,raw)
    monkeypatch.setattr(session_storage,"write_bytes",spy)
    assert write_json(dest,data)==expected==dest.read_bytes()
    state=tmp_path/"session";state.mkdir()
    agent=Agent(state)
    agent.items=data["items"]
    agent.save_transcript()
    raw=(state/"transcript.json").read_bytes()
    assert raw==(state/".state"/"transcript.last_good.json").read_bytes()
    assert agent.transcript_sha==sha(raw)
    if os.getenv("RUST_ANYTHING_MODE")=="new":
        names=[name for name,_ in writes]
        assert "data.json" in names and "transcript.json" in names and "transcript.last_good.json" in names


def test_copied_runtime_persists_without_native_bridge(tmp_path):
    """A task-container runtime contains only its stdlib-compatible scripts."""
    import shutil
    import subprocess
    import sys
    from pathlib import Path
    from freehand.runtime import agent

    runtime = tmp_path / "runtime"
    shutil.copytree(Path(agent.__file__).parent, runtime, ignore=shutil.ignore_patterns("__pycache__"))
    code = """
import sys
from pathlib import Path
import agent
target = Path('transcript.json')
assert agent.write_json(target, {'items': []}) == b'{\\n "items": []\\n}\\n'
assert target.read_bytes() == b'{\\n "items": []\\n}\\n'
assert not target.with_suffix('.json.tmp').exists()
assert 'freehand.session_storage' not in sys.modules
"""
    subprocess.run([sys.executable, "-I", "-c", "import sys; sys.path.insert(0, '.');\n" + code],
                   cwd=runtime, check=True, capture_output=True, timeout=15)
