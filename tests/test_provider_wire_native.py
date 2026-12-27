"""Native wire helpers and stdlib-only copied task runtime compatibility."""
import os
from pathlib import Path
import shutil
import subprocess
import sys

from freehand.runtime import provider_wire


def test_wire_helpers_activated_on_installed_host():
    assert provider_wire.sse_field(b"data: \xff\r\n")==["field","data","\ufffd"]
    assert provider_wire.response_complete({"status":"incomplete","output":[]})
    assert not provider_wire.response_complete({"status":"in_progress"})
    if os.environ.get("RUST_ANYTHING_MODE")=="new":
        assert provider_wire.sse_field.__module__.startswith("provider_wire_rs")
        assert provider_wire.response_complete.__module__.startswith("provider_wire_rs")


def test_copied_wire_runtime_is_stdlib_only(tmp_path):
    shutil.copy2(Path(provider_wire.__file__),tmp_path/"provider_wire.py")
    code="import sys; sys.path.insert(0,'.'); import provider_wire as w; assert w.sse_field(b'data: hi\\n') == ['field','data','hi']; assert w.response_complete({'status':'completed'}); assert 'provider_wire_rs' not in sys.modules"
    subprocess.run([sys.executable,"-I","-c",code],cwd=tmp_path,
                   env={**os.environ,"RUST_ANYTHING_MODE":"new"},check=True,capture_output=True,timeout=10)
