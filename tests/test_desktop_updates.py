"""Offline updater and release tests; dependency-backed checks are also mandatory in desktop CI."""
from pathlib import Path
import shutil
import subprocess

import pytest

ROOT = Path(__file__).resolve().parents[1]


@pytest.mark.parametrize("script", ["desktop_updates.js", "desktop_release_updates.js"])
def test_desktop_update_chain(script):
    node = shutil.which("node")
    if not node or not (ROOT / "desktop/node_modules/electron-updater").exists():
        pytest.skip("Run npm ci in desktop to exercise the update chain")
    result = subprocess.run([node, str(ROOT / "tests" / script)], capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stdout + result.stderr


def test_source_update_chain():
    node = shutil.which("node")
    if not node:
        pytest.skip("Node.js not available")
    result = subprocess.run([node, "--test", str(ROOT / "tests/desktop_source_updates.js")],
                            capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stdout + result.stderr
