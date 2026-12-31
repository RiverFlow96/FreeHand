#!/usr/bin/env python3
"""Verify installed native CLI offline persistence without touching actual user state."""
from __future__ import annotations
import argparse
from http.client import HTTPConnection
import json
import select
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import parse_qs, urlsplit


def stop(process):
    process.terminate()
    try:
        process.communicate(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.communicate()


def start(binary: Path, profile: Path, env: dict[str, str]):
    process = subprocess.Popen([str(binary), "web-lab", str(profile)], cwd=env["HOME"], env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        if not select.select([process.stdout], [], [], 10)[0]:
            raise RuntimeError("Native offline lab did not report readiness within 10 seconds.")
        url = urlsplit(process.stdout.readline().strip())
        if url.hostname != "127.0.0.1" or not url.port:
            raise RuntimeError("Native offline lab did not start on loopback.")
        token = parse_qs(url.query)["token"][0]
    except Exception:
        stop(process)
        raise

    def request(path, body=None):
        connection = HTTPConnection("127.0.0.1", url.port, timeout=5)
        headers = {"Authorization": "Bearer " + token}
        if body is not None:
            headers["Content-Type"] = "application/json"
        try:
            connection.request("POST" if body is not None else "GET", path,
                               body=json.dumps(body) if body is not None else None, headers=headers)
            response = connection.getresponse()
            if response.status != 200:
                raise RuntimeError(f"Native offline request failed: HTTP {response.status}")
            return json.loads(response.read())
        finally:
            connection.close()
    return process, request


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin", required=True, type=Path)
    args = parser.parse_args()
    binary = args.native_bin.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="threadcrest-installed-native-") as tmp:
        home = Path(tmp) / "home"
        home.mkdir(mode=0o700)
        profile = Path(tmp) / "lab"
        env = {"HOME": str(home), "FREEHAND_HOME": str(home), "PATH": "", "LANG": "C.UTF-8"}
        process, request = start(binary, profile, env)
        try:
            sid = request("/api/sessions", {"no_project": True})["id"]
            request(f"/api/sessions/{sid}/message", {"text": "Installed native preview fixture.", "mode": "steer"})
            original = request(f"/api/sessions/{sid}?history=recent")["history"]
            if not any("Installed native preview fixture." in str(entry) for entry in original):
                raise RuntimeError("Expected offline message was not saved.")
        finally:
            stop(process)
        process, request = start(binary, profile, env)
        try:
            reopened = request(f"/api/sessions/{sid}?history=recent")["history"]
            if original != reopened or (home / ".freehand").exists():
                raise RuntimeError("Native lab persistence or legacy-home isolation failed.")
        finally:
            stop(process)
    print("Installed native CLI persists and reopens the same offline conversation, without a legacy home.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
