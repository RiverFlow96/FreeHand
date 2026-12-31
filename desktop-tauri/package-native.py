#!/usr/bin/env python3
"""Create a separate Linux native-preview archive after real binary smoke checks."""
from __future__ import annotations
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = json.loads((ROOT / "desktop-tauri/tauri.conf.json").read_text())["version"]
PAYLOAD = {
    "desktop/build/icon.png": "share/icons/threadcrest.png",
    "LICENSE": "share/licenses/LICENSE",
    "THIRD_PARTY_NOTICES.md": "share/licenses/THIRD_PARTY_NOTICES.md",
    "docs/brand/wordmark-font-license.txt": "share/licenses/wordmark-font-license.txt",
    "desktop-tauri/install-native-preview.sh": "install-local.sh",
    "desktop-tauri/verify-preview.sh": "verify-local.sh",
}


def sha256(path: Path) -> str:
    result = hashlib.sha256()
    with path.open("rb") as handle:
        for part in iter(lambda: handle.read(1024 * 1024), b""):
            result.update(part)
    return result.hexdigest()


def check_executable(path: Path) -> Path:
    path = path.resolve()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise SystemExit(f"Compiled native executable is missing: {path}")
    with path.open("rb") as handle:
        header = handle.read(20)
    if (len(header) != 20 or not header.startswith(b"\x7fELF")
            or header[4:6] != b"\x02\x01" or int.from_bytes(header[18:20], "little") != 62):
        raise SystemExit("Expected a Linux x86_64 ELF binary, not a script or foreign build.")
    return path


def clean_environment(home: Path) -> dict[str, str]:
    home.mkdir(mode=0o700)
    return {"PATH": "/usr/bin:/bin", "HOME": str(home), "XDG_CONFIG_HOME": str(home / "config"),
            "XDG_CACHE_HOME": str(home / "cache"), "XDG_DATA_HOME": str(home / "data"),
            "FREEHAND_HOME": str(home), "LANG": "C.UTF-8"}


def check_binary_pair(native: Path, desktop: Path, work: Path) -> None:
    env = clean_environment(work / "home")
    for executable, label in ((native, f"freehand-native {VERSION}"),
                              (desktop, f"Threadcrest Rust preview {VERSION}")):
        version = subprocess.check_output([str(executable), "--version"], env=env, text=True, timeout=15)
        if version.strip() != label:
            raise SystemExit("The native executables must match the declared package version.")
        linked = subprocess.check_output(["ldd", str(executable)], env=env, text=True, timeout=15)
        if "not found" in linked:
            raise SystemExit("A required native runtime library is missing; do not package this build.")
    for flags in (["--headless-check"], ["--demo-quota", "--headless-check"]):
        subprocess.run([str(desktop), *flags], check=True, env=env, timeout=30)


def archive_tree(tree: Path, archive: Path) -> None:
    with archive.open("xb") as raw:
        with gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w", format=tarfile.PAX_FORMAT) as tar:
                for path in sorted([tree, *tree.rglob("*")]):
                    if path.is_symlink() or not (path.is_file() or path.is_dir()):
                        raise SystemExit("Unexpected archive entry.")
                    info = tar.gettarinfo(str(path), arcname=str(path.relative_to(tree.parent)))
                    info.uid = info.gid = 0
                    info.uname = info.gname = ""
                    info.mtime = 0
                    if path.is_file():
                        with path.open("rb") as source:
                            tar.addfile(info, source)
                    else:
                        tar.addfile(info)


def package_pair(native: Path, desktop: Path, dest: Path, commit: str, profile: str) -> Path:
    name = f"threadcrest-native-preview-{VERSION}-linux-x86_64-{profile}"
    archive = dest / f"{name}.tar.gz"
    sidecar = dest / f"{name}.tar.gz.sha256"
    if archive.exists() or sidecar.exists():
        raise SystemExit("Refusing to replace an existing candidate archive.")
    with tempfile.TemporaryDirectory(prefix="threadcrest-native-package-", dir=dest) as tmp:
        work = Path(tmp)
        check_binary_pair(native, desktop, work)
        tree = work / name
        tree.mkdir()
        items = {native: "bin/threadcrest-native-cli", desktop: "bin/threadcrest-native-preview",
                 **{ROOT / path: target for path, target in PAYLOAD.items()}}
        hashes = {}
        for src, relative in items.items():
            target = tree / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, target)
            target.chmod(0o755 if relative.startswith("bin/") or relative.endswith(".sh") else 0o644)
            hashes[relative] = sha256(target)
        manifest = {"name": "Threadcrest Native Preview", "version": VERSION,
                    "target": "linux-x86_64", "profile": profile, "source_commit": commit,
                    "channel": "native-preview", "default_application_unchanged": True,
                    "validated": ["version", "dynamic_libraries", "offline_composer", "synthetic_quota"],
                    "not_validated_by_packaging": ["graphical_wayland", "host_namespace_isolation", "live_provider_parity"],
                    "sha256": hashes}
        (tree / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        hashes["manifest.json"] = sha256(tree / "manifest.json")
        (tree / "SHA256SUMS").write_text("".join(f"{value}  {key}\n" for key, value in sorted(hashes.items())))
        staged = work / archive.name
        archive_tree(tree, staged)
        os.link(staged, archive)
        with sidecar.open("x") as handle:
            handle.write(f"{sha256(archive)}  {archive.name}\n")
    return archive


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--native-bin", type=Path, required=True)
    parser.add_argument("--desktop-bin", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--profile", choices=("debug", "release"), default="release")
    args = parser.parse_args()
    if platform.system() != "Linux" or platform.machine() not in ("x86_64", "AMD64"):
        raise SystemExit("This release-candidate packaging path currently supports Linux x86_64.")
    status = subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"],
                                     cwd=ROOT, text=True)
    if status.strip():
        raise SystemExit("Commit or discard tracked source changes before creating a candidate.")
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    dest = args.output_dir.resolve()
    dest.mkdir(parents=True, exist_ok=True)
    artifact = package_pair(check_executable(args.native_bin), check_executable(args.desktop_bin), dest,
                            commit, args.profile)
    print(f"Verified native preview archive: {artifact}\nSHA-256: {sha256(artifact)}")
    print("No release published. Stable Python/Electron remains untouched.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
