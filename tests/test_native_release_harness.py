"""Test candidate packaging and independent installation with dummy executables."""
import hashlib
import os
import platform
import shutil
import subprocess
import sys
import tarfile

import pytest

from test_native_verifier import ROOT, fake_preview, load_script


def test_native_archive_deterministic_and_no_symlinks(tmp_path):
    module = load_script("package-native.py")
    tree = tmp_path / "candidate"
    tree.mkdir()
    (tree / "manifest.json").write_text("fixture")
    a, b = tmp_path / "a.tar.gz", tmp_path / "b.tar.gz"
    module.archive_tree(tree, a)
    module.archive_tree(tree, b)
    assert hashlib.sha256(a.read_bytes()).digest() == hashlib.sha256(b.read_bytes()).digest()
    with tarfile.open(a) as tar:
        assert tar.getnames() == ["candidate", "candidate/manifest.json"]
    (tree / "untrusted-link").symlink_to("/etc/passwd")
    with pytest.raises(SystemExit):
        module.archive_tree(tree, tmp_path / "bad.tar.gz")


@pytest.mark.skipif(sys.platform != "linux" or platform.machine() not in ("x86_64", "AMD64"),
                    reason="Native preview installer accepts only the Linux x86_64 archive")
def test_native_preview_install_is_separate_and_checksum_guarded(tmp_path):
    source = tmp_path / "archive"
    source.mkdir()
    module = load_script("package-native.py")
    for original, path in module.PAYLOAD.items():
        target = source / path
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / original, target)
    (source / "bin").mkdir()
    shutil.copyfile(fake_preview(tmp_path), source / "bin/threadcrest-native-preview")
    (source / "bin/threadcrest-native-cli").write_text('#!/bin/sh\necho "freehand-native 0.3.0"\n')
    for binary in (source / "bin").iterdir():
        binary.chmod(0o755)
    (source / "manifest.json").write_text("{}")
    payload = [*module.PAYLOAD.values(), "bin/threadcrest-native-preview", "bin/threadcrest-native-cli",
               "manifest.json"]
    (source / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256((source / item).read_bytes()).hexdigest()}  {item}\n" for item in sorted(payload)))
    home = tmp_path / "operator-home"
    home.mkdir()
    legacy = home / ".freehand"
    legacy.mkdir()
    (legacy / "keep").write_text("untouched")
    stable = home / ".local/bin/threadcrest"
    stable.parent.mkdir(parents=True)
    stable.write_text("original")
    env = dict(os.environ, HOME=str(home), OPENAI_API_KEY="synthetic")
    install = ["bash", str(source / "install-local.sh")]
    result = subprocess.run(install, cwd=source, env=env, text=True, capture_output=True, timeout=20)
    if os.geteuid() == 0:
        assert result.returncode != 0 and "not root" in result.stderr
        return
    assert result.returncode == 0, result.stderr
    assert stable.read_text() == "original"
    assert (legacy / "keep").read_text() == "untouched"
    assert (home / ".local/bin/threadcrest-native-preview").is_symlink()
    desktop = home / ".local/share/applications/io.github.riverflow96.threadcrest.preview.desktop"
    assert "Name=Threadcrest Native Preview" in desktop.read_text()
    assert "--lab" in desktop.read_text()
    assert (home / ".local/opt/threadcrest-native-preview/0.3.0/verify-local.sh").exists()
    result = subprocess.run(install, cwd=source, env=env, text=True, capture_output=True, timeout=20)
    assert result.returncode != 0 and "already installed" in result.stderr
    (source / "bin/threadcrest-native-cli").write_text("tampered")
    result = subprocess.run(install, cwd=source, env=env, text=True, capture_output=True, timeout=20)
    assert result.returncode != 0 and "Checksum mismatch" in result.stderr


@pytest.mark.parametrize("system,machine", [("Darwin", "arm64"), ("Windows", "AMD64"), ("Linux", "aarch64")])
def test_packaging_rejects_unsupported_host_before_using_paths(tmp_path, monkeypatch, system, machine):
    module = load_script("package-native.py")
    output = tmp_path / "output"
    monkeypatch.setattr(module.platform, "system", lambda: system)
    monkeypatch.setattr(module.platform, "machine", lambda: machine)
    monkeypatch.setattr(sys, "argv", ["package-native.py", "--native-bin", str(tmp_path / "native"),
                                      "--desktop-bin", str(tmp_path / "desktop"), "--output-dir", str(output)])
    monkeypatch.setattr(module.subprocess, "check_output", lambda *args, **kwargs: pytest.fail("Unexpected subprocess"))
    with pytest.raises(SystemExit, match="supports Linux x86_64"):
        module.main()
    assert not output.exists()


def test_workflow_dispatch_only():
    workflow = (ROOT / ".github/workflows/native-preview.yml").read_text()
    assert "workflow_dispatch:" in workflow
    assert "contents: read" in workflow
    assert "contents: write" not in workflow
    assert "cargo +1.101.0 build --locked --release" in workflow
    assert "run-native-contracts.py" in workflow and "--require-window" in workflow
    assert "upload-artifact" in workflow and "gh release" not in workflow
    assert '"active": false' in (ROOT / "desktop-tauri/tauri.conf.json").read_text()
