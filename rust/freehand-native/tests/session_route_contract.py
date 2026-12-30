"""Resolve real FreeHand config-shaped metadata without files, secrets or network."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

from contract import BIN
from freehand import modelmetadata, session_config

ORIGIN = "https://api.openai.com"
BASE = ORIGIN + "/v1"
AVAIL = {"active": "alice", "ready_accounts": ["alice", "bob"], "available_keys": ["CUSTOM_KEY"]}
ALICE = {"provider": "openai-responses", "auth": "chatgpt", "chatgpt_account": "alice",
         "model": "gpt-6.3-astra", "reasoning_effort": "high"}
BOB = {**ALICE, "chatgpt_account": "bob", "model": "gpt-6.2-sol", "reasoning_effort": "medium"}
SETTINGS = {**ALICE, "active_connection": "a", "connections": {
    "a": {"name": "A", "config": BOB},  # stale from old CLI; the flat settings win.
    "b": {"name": "B", "config": BOB},
    "c": {"name": "C", "config": {"provider": "openai-chat", "auth": "api_key",
                                  "api_base": "https://example.invalid/v1", "api_key_env": "CUSTOM_KEY",
                                  "model": "custom"}}}}


class SessionRouteContract(unittest.TestCase):
    def run_plan(self, settings, selection=None, availability=AVAIL, origin=ORIGIN, ok=True):
        with tempfile.TemporaryDirectory() as home:
            env = {"HOME": home, "FREEHAND_HOME": home, "PATH": "",
                   "CUSTOM_KEY": "ENV-SECRET-MUST-NOT-BE-READ"}
            p = subprocess.run([BIN, "inspect-session-route"], env=env, cwd=home, text=True,
                               input=json.dumps({"settings": settings, "selection": selection or {},
                                                 "availability": availability, "approved_origin": origin}),
                               capture_output=True, timeout=5)
            self.assertEqual(list(Path(home).iterdir()), [])
        self.assertNotIn("ENV-SECRET-MUST-NOT-BE-READ", p.stdout + p.stderr)
        data = json.loads(p.stdout)
        self.assertEqual(p.returncode == 0, ok, data)
        return data

    def test_active_flat_and_inactive_isolation(self):
        first = self.run_plan(SETTINGS)
        self.assertEqual((first["connection_id"], first["route"]["account"], first["model"]),
                         ("a", "alice", ALICE["model"]))
        other = self.run_plan(SETTINGS, {"connection_id": "b"})
        self.assertEqual((other["connection_id"], other["route"]["account"], other["model"]),
                         ("b", "bob", BOB["model"]))
        custom = self.run_plan(SETTINGS, {"connection_id": "c"}, origin="https://example.invalid")
        self.assertEqual(custom["route"]["kind"], "api_key")
        self.assertEqual(custom["route"]["key_name"], "CUSTOM_KEY")
        self.assertIsNone(custom["route"]["account"])

    def test_model_and_effort_match_original_pure_catalog(self):
        for model in ("gpt-6.3-astra", "gpt-6.2-sol", "gpt-6.1-sol", "unknown-model"):
            for effort in modelmetadata.LEVELS:
                with self.subTest(model=model, effort=effort):
                    actual = self.run_plan(SETTINGS, {"connection_id": "b", "model": model,
                                                      "reasoning_effort": effort})
                    levels = modelmetadata.efforts([modelmetadata.bundled_efforts()], BASE, model)
                    if levels is None:
                        levels = list(modelmetadata.DEFAULT_EFFORTS)
                    expect = session_config.fit_effort(effort, levels, list(modelmetadata.LEVELS), "high")
                    self.assertEqual(actual["model"], model)
                    self.assertEqual(actual["reasoning_effort"], expect)
                    self.assertEqual(actual["route"]["account"], "bob")

    def test_unknown_and_revoked_selection_never_fall_back(self):
        self.run_plan(SETTINGS, {"connection_id": "missing"}, ok=False)
        missing = {**AVAIL, "ready_accounts": ["alice"]}
        self.assertEqual(self.run_plan(SETTINGS, {"connection_id": "b"}, availability=missing,
                                      ok=False)["kind"], "NeedLogin")
        self.run_plan(SETTINGS, {"connection_id": "c"}, origin=ORIGIN, ok=False)
        self.run_plan(SETTINGS, {"connection_id": "c"}, origin="https://example.invalid",
                      availability={**AVAIL, "available_keys": []}, ok=False)

    def test_legacy_default_and_unsupported_fields(self):
        self.assertEqual(self.run_plan({"auth": "chatgpt"})["model"], "gpt-6.1-sol")
        for setting in ({"gateway": {}}, {"model_options": {}}, {"service_tier": "fast"},
                        {"context_window": 10}, {"request_extra": {}}, {"auth": "google"},
                        {"provider": "copilot"}, {"api_base": "http://127.0.0.1:1234"}):
            self.run_plan({**ALICE, **setting}, ok=False)
        self.run_plan(SETTINGS, {"connection_id": "b", "model": "a\nb"}, ok=False)
        self.run_plan(SETTINGS, {"connection_id": "b", "secret": "not-allowed"}, ok=False)


if __name__ == "__main__":
    unittest.main()
