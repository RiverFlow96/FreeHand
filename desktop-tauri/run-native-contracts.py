#!/usr/bin/env python3
"""Run independent native protocol contracts with explicitly built binaries."""
from __future__ import annotations
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CONTRACTS = ROOT / "rust/freehand-native/tests"
JS_TESTS = ("lab_settings_ui.js", "lab_stream_ui.js", "native_accounts_ui_test.cjs")


def isolated_env(scratch: Path, native: Path, desktop: Path) -> dict[str, str]:
    home = scratch / "home"
    home.mkdir(mode=0o700)
    env = {"HOME": str(home), "USERPROFILE": str(home), "FREEHAND_HOME": str(home),
           "PATH": os.environ.get("PATH", os.defpath), "LANG": "C.UTF-8",
           "TMPDIR": str(scratch), "FREEHAND_NATIVE_BIN": str(native), "FREEHAND_TAURI_BIN": str(desktop),
           "FREEHAND_NO_UPDATE_CHECK": "1", "NO_PROXY": "127.0.0.1,localhost"}
    libs = os.environ.get("FREEHAND_TAURI_LIBS")
    if libs:
        env["FREEHAND_TAURI_LIBS"] = libs
        env["LD_LIBRARY_PATH"] = libs
    for key, suffix in (("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                        ("XDG_CACHE_HOME", "cache"), ("XDG_RUNTIME_DIR", "runtime")):
        folder = scratch / suffix
        folder.mkdir(mode=0o700)
        env[key] = str(folder)
    return env


def checked_binary(path: Path) -> Path:
    path = path.resolve()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise SystemExit(f"Build the native executable first: {path}")
    return path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin", type=Path, required=True)
    parser.add_argument("--desktop-bin", type=Path, required=True)
    args = parser.parse_args()
    native, desktop = checked_binary(args.native_bin), checked_binary(args.desktop_bin)
    with tempfile.TemporaryDirectory(prefix="threadcrest-native-contracts-") as tmp:
        env = isolated_env(Path(tmp), native, desktop)
        subprocess.run([sys.executable, "-m", "unittest", "discover", "-s", str(CONTRACTS),
                        "-p", "*contract.py", "-v"], cwd=ROOT, env=env, check=True)
        for test in JS_TESTS:
            subprocess.run(["node", str(CONTRACTS / test)], cwd=ROOT, env=env, check=True)
        subprocess.run([sys.executable, str(ROOT / "desktop-tauri/preview-ws.py"), "--self-test",
                        "--binary", str(native)], cwd=ROOT, env=env, check=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
