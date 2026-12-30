"""Independent original-store startup checks; no actual HOME, tokens, or endpoints."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from contract import BIN
from freehand import connections, session
from freehand.runtime import auth

ORIGIN = "https://api.openai.com"
MARK = "SYNTHETIC-PRIVATE-CANARY"


@unittest.skipUnless(os.name == "posix", "Unix filesystem safety policy")
class LegacyStoreContract(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.home = self.root / "chosen"
        self.home.mkdir(mode=0o700)
        self.ambient = self.root / "ambient"
        self.ambient.mkdir(mode=0o700)
        self.env = {"HOME": str(self.ambient), "FREEHAND_HOME": str(self.ambient),
                    "PATH": "", "OPENAI_API_KEY": MARK + "-environment",
                    "CUSTOM_KEY": MARK + "-environment"}
        self.config = {"provider": "openai-responses", "auth": "chatgpt", "model": "gpt-6.3-astra",
                       "chatgpt_account": "a", "reasoning_effort": "high"}
        self.state = {"active": "a", "accounts": {
            "a": {"email": "a@example.invalid", "access_token": MARK + "-access-a",
                  "refresh_token": MARK + "-refresh-a", "plan_usage": True},
            "b": {"email": "b@example.invalid", "access_token": MARK + "-access-b",
                  "refresh_token": MARK + "-refresh-b", "plan_usage": True},
            "revoked": {"refresh_token": MARK + "-revoked", "plan_usage": False}},
            "api_keys": {"CUSTOM_KEY": MARK + "-saved-key"}}
        self.write(self.config, self.state)

    def write(self, config, state):
        # Exercise the original writer and its original auth.json schema.
        with patch.dict(os.environ, {"FREEHAND_HOME": str(self.home)}, clear=False):
            session.write_settings(config)
        auth.Store(self.home).save(state)

    def snapshot(self):
        return {p.name: (p.stat().st_mode, hashlib.sha256(p.read_bytes()).hexdigest())
                for p in self.home.iterdir() if p.is_file() and not p.is_symlink()}

    def invoke(self, *args, ok=True, home=None, binary=BIN, flag="inspect-config"):
        before = self.snapshot()
        env = dict(self.env)
        if flag == "--inspect-config" and os.environ.get("FREEHAND_TAURI_LIBS"):
            env["LD_LIBRARY_PATH"] = os.environ["FREEHAND_TAURI_LIBS"]
        result = subprocess.run([str(binary), flag, str(home or self.home), *args],
                                cwd=self.root, env=env, capture_output=True, text=True, timeout=4)
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        self.assertNotIn(MARK, result.stdout + result.stderr)
        self.assertNotIn("@example.invalid", result.stdout + result.stderr)
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(list(self.ambient.iterdir()), [])
        return json.loads(result.stdout) if result.stdout else None

    def test_original_writer_and_named_inactive_profile(self):
        cfg = {**self.config, "active_connection": "a", "connections": {
            "a": {"name": "Alice", "config": {"model": "stale"}},
            "b": {"name": "Bob", "config": {**self.config, "chatgpt_account": "b",
                                           "model": "gpt-6.2-sol", "reasoning_effort": "medium"}}}}
        self.write(cfg, self.state)
        expected = connections.materialize(cfg)
        for profile in ("a", "b"):
            plan = self.invoke(ORIGIN, profile)
            route = plan["route"]
            original = expected["connections"][profile]["config"]
            self.assertEqual(route["route"]["account"], original["chatgpt_account"])
            self.assertEqual(route["model"], original["model"])
            self.assertEqual(route["reasoning_effort"], original["reasoning_effort"])
            self.assertFalse(plan["network_enabled"])
            self.assertFalse(plan["dispatch_enabled"])
            self.assertFalse(plan["credential_dispatch_enabled"])
        self.invoke(ORIGIN, "unavailable", ok=False)

    def test_revoked_or_missing_account_never_falls_back(self):
        for account in ("revoked", "absent"):
            self.write({**self.config, "chatgpt_account": account}, self.state)
            self.assertEqual(self.invoke(ORIGIN, ok=False)["kind"], "NeedLogin")
        self.write(self.config, self.state)
        (self.home / "auth.json").unlink()
        self.assertEqual(self.invoke(ORIGIN, ok=False)["kind"], "NeedLogin")

    def test_saved_key_names_only_no_environment_fallback(self):
        cfg = {"provider": "openai-chat", "auth": "api_key",
               "api_base": "https://example.invalid/v1", "api_key_env": "CUSTOM_KEY",
               "model": "local"}
        self.write(cfg, self.state)
        route = self.invoke("https://example.invalid")["route"]["route"]
        self.assertEqual(route["kind"], "api_key")
        self.assertEqual(route["key_name"], "CUSTOM_KEY")
        self.invoke(ORIGIN, ok=False)
        self.write(cfg, {**self.state, "api_keys": {}})
        self.assertEqual(self.invoke("https://example.invalid", ok=False)["kind"], "NeedLogin")

    def test_blocks_relative_and_symlink_ancestor(self):
        self.invoke(ORIGIN, home=Path("chosen"), ok=False)
        symlink = self.root / "link"
        symlink.symlink_to(self.root, target_is_directory=True)
        self.invoke(ORIGIN, home=symlink / "chosen", ok=False)
        self.invoke(ORIGIN, home=self.root / "chosen" / ".." / "chosen", ok=False)

    def test_private_dir_and_files(self):
        self.home.chmod(0o755)
        self.invoke(ORIGIN, ok=False)
        self.home.chmod(0o700)
        for name in ("auth.json", "config.json"):
            file = self.home / name
            file.chmod(0o644 if name == "auth.json" else 0o666)
            self.invoke(ORIGIN, ok=False)
            file.chmod(0o600)

    def test_link_and_special_files_and_bounds(self):
        file = self.home / "auth.json"
        outside = self.root / "outside"
        file.rename(outside)
        file.symlink_to(outside)
        self.invoke(ORIGIN, ok=False)
        file.unlink()
        file.hardlink_to(outside)
        self.invoke(ORIGIN, ok=False)
        file.unlink()
        os.mkfifo(file, 0o600)
        self.invoke(ORIGIN, ok=False)
        file.unlink()
        file.write_bytes(b" " * 1_000_001)
        file.chmod(0o600)
        self.invoke(ORIGIN, ok=False)

    def test_malformed_data_fails_closed_without_leaking(self):
        file = self.home / "auth.json"
        for content in (MARK, "[]", '{"accounts": []}', '{"active": 123}'):
            file.write_text(content)
            self.invoke(ORIGIN, ok=False)
        self.write(self.config, self.state)
        (self.home / "config.json").write_text(MARK)
        self.invoke(ORIGIN, ok=False)

    def test_tauri_uses_same_preflight(self):
        desktop = os.environ.get("FREEHAND_TAURI_BIN")
        if not desktop:
            self.skipTest("actual desktop binary not requested")
        expected = self.invoke(ORIGIN)
        self.assertEqual(self.invoke(ORIGIN, binary=desktop, flag="--inspect-config"), expected)
        self.invoke(ORIGIN, home=Path("chosen"), binary=desktop, flag="--inspect-config", ok=False)


if __name__ == "__main__":
    unittest.main()
