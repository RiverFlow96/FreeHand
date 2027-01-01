"""Byte-compatible atomic session storage and failure behavior."""
import errno
import json
import os
from concurrent.futures import ThreadPoolExecutor

import pytest

from freehand import session, session_storage, session_config


def test_exact_existing_format_and_private_write(tmp_path):
    if os.getenv("RUST_ANYTHING_MODE") == "new":
        assert session_storage._write_native is not None
        assert session_config.fit_effort.__module__.startswith("session_config_rs")
        assert session_config.model_list.__module__.startswith("session_config_rs")
    old=tmp_path/"old"/"config.json"
    new=tmp_path/"new"/"config-é-文.json"
    data={"model":"文😀","request_extra":{"temperature":-0.0},"number":10**30,"auth":"chatgpt","chatgpt_account":"fixture"}
    session_storage.write_python(old,data)
    session._atomic_write_json(new,data)
    assert new.read_bytes()==old.read_bytes()
    assert json.loads(new.read_text(encoding="utf-8"))==data
    if os.name=="posix" and session_storage._write_native is not None:
        assert new.stat().st_mode & 0o777 == 0o600


def test_bad_json_and_replace_failure_preserve_existing_file(tmp_path):
    target=tmp_path/"config.json"
    target.write_text('{"old":true}')
    with pytest.raises(TypeError):
        session._atomic_write_json(target,object())
    assert target.read_text()=='{"old":true}'
    directory=tmp_path/"directory"
    directory.mkdir()
    (directory/"file").write_text("old")
    with pytest.raises(OSError):
        session._atomic_write_json(directory,{"new":1})
    assert (directory/"file").read_text()=="old"


def test_concurrent_settings_updates_are_not_lost():
    names=[f"fixture_setting_{i}" for i in range(24)]
    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(lambda k:session.save_setting(k,k),names))
    current=session.read_settings()
    assert all(current[k]==k for k in names)


@pytest.mark.skipif(os.name!="posix",reason="Unix surrogateescape")
def test_non_utf8_storage_path(tmp_path):
    target=tmp_path/os.fsdecode(b"settings-\xff.json")
    # Probe only filesystem support; never skip a failure from the storage implementation.
    try:
        target.touch()
    except OSError as exc:
        if exc.errno == errno.EILSEQ:
            pytest.skip("Filesystem rejects non-UTF-8 names")
        raise
    target.unlink()
    session._atomic_write_json(target,{"x":1})
    assert json.loads(target.read_bytes())=={"x":1}
