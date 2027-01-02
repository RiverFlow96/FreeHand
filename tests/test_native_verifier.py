"""Test native verification tooling using explicit dummy binaries; not Rust execution."""
from pathlib import Path
import importlib.util
import os
import subprocess
import sys

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "desktop-tauri/verify-preview.sh"


def load_script(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "desktop-tauri" / name)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def fake_preview(tmp_path):
    path = tmp_path / "preview"
    path.write_text("""#!/bin/sh
set -eu
test -z "${OPENAI_API_KEY:-}"
test -z "${CODEX_HOME:-}"
test -z "${ALL_PROXY:-}"
test "$HOME" != "/fake-operator-home"
test -d "$HOME"
case "$*" in
  "--version") echo "Threadcrest Rust preview 0.3.0";;
  "--headless-check") echo "offline check";;
  "--demo-quota --headless-check") echo "synthetic limits";;
  "--sandbox-check --operator-approved-sandbox") echo "mock namespace check";;
  "--smoke-exit-ms 8000") echo "Threadcrest preview page loaded";;
  *) exit 3;;
esac
""")
    path.chmod(0o700)
    return path


def run_verify(path, *flags, display=False):
    env = dict(os.environ, HOME="/fake-operator-home", OPENAI_API_KEY="synthetic",
               CODEX_HOME="/fake-codex-home", ALL_PROXY="synthetic-proxy")
    for key in ("DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"):
        env.pop(key, None)
    if display:
        env["WAYLAND_DISPLAY"] = "mock-wayland"
    return subprocess.run(["bash", str(SCRIPT), "--binary", str(path), *flags],
                          capture_output=True, text=True, timeout=15, env=env)


@pytest.mark.skipif(sys.platform != "linux", reason="Native preview verifier requires Linux GTK/GNU utilities")
def test_preview_verifier_disposable_state(tmp_path):
    binary = fake_preview(tmp_path)
    result = run_verify(binary)
    assert result.returncode == 0, result.stderr
    assert "window test not run" in result.stdout
    assert run_verify(binary, "--require-window").returncode != 0


@pytest.mark.skipif(sys.platform != "linux", reason="Native preview verifier requires Linux GTK/GNU utilities")
def test_graphical_verifier_accepts_current_brand_marker_and_explicit_sandbox(tmp_path):
    binary = fake_preview(tmp_path)
    result = run_verify(binary, "--require-window", "--require-sandbox", display=True)
    assert result.returncode == 0, result.stderr
    assert "Tauri window loaded successfully" in result.stdout
    assert "mock namespace check" in result.stdout
    binary.write_text(binary.read_text().replace("Threadcrest preview page loaded", "FreeHand preview page loaded"))
    assert run_verify(binary, "--require-window", display=True).returncode != 0


@pytest.mark.skipif(os.name != "posix", reason="POSIX Bash host guard; Windows packaging rejection is tested separately")
@pytest.mark.parametrize("script,system,machine,message", [
    ("verify-preview.sh", "Darwin", "arm64", "verification currently supports Linux only"),
    ("verify-preview.sh", "MINGW64_NT", "x86_64", "verification currently supports Linux only"),
    ("install-native-preview.sh", "Darwin", "arm64", "installation currently supports Linux x86_64 only"),
    ("install-native-preview.sh", "MINGW64_NT", "x86_64", "installation currently supports Linux x86_64 only"),
    ("install-native-preview.sh", "Linux", "aarch64", "installation currently supports Linux x86_64 only"),
])
def test_native_shell_tools_reject_unsupported_hosts_without_changes(tmp_path, script, system, machine, message):
    home = tmp_path / "home"
    home.mkdir()
    shims = tmp_path / "shims"
    shims.mkdir()
    uname = shims / "uname"
    uname.write_text(f'#!/bin/sh\ncase "$1" in -s) echo {system};; -m) echo {machine};; *) exit 4;; esac\n')
    uname.chmod(0o700)
    env = dict(os.environ, HOME=str(home), PATH=os.pathsep.join((str(shims), os.defpath)))
    result = subprocess.run(["bash", str(ROOT / "desktop-tauri" / script)], cwd=tmp_path, env=env,
                            capture_output=True, text=True, timeout=10)
    assert result.returncode == 2, result.stderr
    assert message in result.stderr
    assert result.stdout == ""
    assert list(home.iterdir()) == []


def test_contract_runner_allowlists_environment(tmp_path, monkeypatch):
    module = load_script("run-native-contracts.py")
    for key in ("OPENAI_API_KEY", "CODEX_HOME", "ALL_PROXY"):
        monkeypatch.setenv(key, "synthetic")
    env = module.isolated_env(tmp_path, tmp_path / "native", tmp_path / "desktop")
    assert not {"OPENAI_API_KEY", "CODEX_HOME", "ALL_PROXY"} & env.keys()
    assert env["FREEHAND_NATIVE_BIN"] == str(tmp_path / "native")
    assert env["FREEHAND_TAURI_BIN"] == str(tmp_path / "desktop")
    assert Path(env["HOME"]).is_dir()
    assert Path(env["XDG_RUNTIME_DIR"]).is_dir()
