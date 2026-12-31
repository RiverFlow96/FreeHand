"""No sandbox/model execution here. Real isolation is verified only on the
target Linux host by the separately authorized sandbox-check command."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from contract import BIN


class SandboxGateContract(unittest.TestCase):
    def test_native_missing_approvals_never_starts_provider_or_sandbox(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            state=root/"state"
            args=[BIN,"web-connected-shell",str(state),str(root/"auth"),str(root/"workspace"),
                  "https://api.openai.com","-","--operator-approved-live","--operator-approved-workspace"]
            p=subprocess.run(args,capture_output=True,text=True,timeout=5)
            self.assertNotEqual(p.returncode,0)
            self.assertFalse(state.exists())
            self.assertIn("Usage:",p.stderr)
            self.assertFalse(list(root.iterdir()))

    def test_hidden_child_refuses_invalid_invocation_without_running_bwrap(self):
        p=subprocess.run([BIN,"__native-sandbox-child","not-a-valid-invocation"],
                         capture_output=True,text=True,timeout=5)
        self.assertNotEqual(p.returncode,0)
        self.assertIn("Invalid sandbox child invocation",p.stderr)

    @unittest.skipUnless(os.environ.get("FREEHAND_TAURI_BIN"),"desktop executable not supplied")
    def test_desktop_shell_is_not_a_headless_fixture_and_needs_approval(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            env=dict(os.environ,LD_LIBRARY_PATH=os.environ.get("FREEHAND_TAURI_LIBS",""))
            cmd=[os.environ["FREEHAND_TAURI_BIN"],"--connected-shell",str(root/"state"),str(root/"auth"),
                 str(root/"project"),"https://api.openai.com","-","--operator-approved-live","--operator-approved-workspace"]
            for args in [cmd,cmd+["--operator-approved-sandbox","--headless-check"]]:
                result=subprocess.run(args,capture_output=True,text=True,env=env,timeout=5)
                self.assertNotEqual(result.returncode,0)
                self.assertFalse(list(root.iterdir()))
