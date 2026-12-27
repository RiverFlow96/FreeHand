"""Build the temporary ABI3 bridge without installing anything in the Python environment."""
from pathlib import Path
import os
import shutil
import subprocess
import sys

root = Path(__file__).resolve().parent
env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"))
subprocess.run(["cargo", "build", "--locked", "--release", "--features", "python"], cwd=root, env=env, check=True)
if sys.platform == "win32":
    library, dest = "session_storage_rs.dll", "_native.pyd"
elif sys.platform == "darwin":
    library, dest = "libsession_storage_rs.dylib", "_native.abi3.so"
else:
    library, dest = "libsession_storage_rs.so", "_native.abi3.so"
shutil.copy2(root / "target" / "release" / library, root / "python" / "session_storage_rs" / dest)
