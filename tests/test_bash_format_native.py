import importlib.util
import os
from pathlib import Path
from freehand.runtime import bash_format


def test_truncate_native():
    if os.getenv("RUST_ANYTHING_MODE")=="new":
        assert bash_format.truncate_middle.__module__.startswith("bash_format_rs")
    assert bash_format.truncate_middle("abc🧊def",3,"/x")=="a\n…[4 chars truncated; full output: /x]…\nef"
    assert bash_format.truncate_middle("abc",2**80,None)=="abc"


def test_copied_runtime_keeps_python(monkeypatch):
    monkeypatch.setenv("RUST_ANYTHING_MODE","new")
    spec=importlib.util.spec_from_file_location("standalone_bash_format",Path(bash_format.__file__))
    mod=importlib.util.module_from_spec(spec);spec.loader.exec_module(mod)
    assert mod.truncate_middle.__module__=="standalone_bash_format"
    assert mod.truncate_middle("abc",0,None)=="abc"
