"""Native executable builds the same request as the unaccelerated Python reference. No network."""
import json
import os
from pathlib import Path
import random
import subprocess
import sys
import unittest
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "src"))
from freehand.runtime import providers, responses_request  # noqa: E402

BIN = Path(os.environ.get("FREEHAND_NATIVE_BIN", ROOT / "rust/freehand-native/target/debug/freehand-native")).resolve()


def native(spec):
    p = subprocess.run([str(BIN), "build-responses-request"],
                       input=json.dumps(spec, ensure_ascii=True), text=True, capture_output=True,
                       env={"PATH": "", "LANG": "C.UTF-8"}, timeout=5, check=True)
    return json.loads(p.stdout)


class Requests(unittest.TestCase):
    def test_reference_matrix(self):
        r = random.Random(42627)
        for _ in range(120):
            items = [
                {"type": "message", "id": "u", "role": "user", "content": [{"type": "input_text", "text": "你好 🦀"}]},
                {"type": "reasoning", "id": "r", "encrypted_content": r.choice(["encrypted-fixture", ""])},
                {"type": "function_call", "id": "f", "call_id": "c", "name": "echo", "arguments": "{}"},
                {"type": "function_call_output", "id": "keep", "call_id": "c", "output": "result"},
                {"type": "clock_call", "id": "t"}, {"type": "current_time_reminder"},
            ]
            cfg = {"model": "gateway-gpt-6.3-astra", "accounts": {"gateway-": "fixture-a"},
                   "stream": r.choice([True, False]), "reasoning_effort": r.choice(["low", "high", "persistent"]),
                   "max_output_tokens": r.choice([None, 1024, "0"]), "reasoning_summary": r.choice([None, "auto"]),
                   "service_tier": r.choice([None, "default"]), "prompt_cache_key": r.choice([True, False]),
                   "parallel_tool_calls": r.choice([True, False])}
            plan, compact = r.choice([True, False]), r.choice([True, False])
            a = SimpleNamespace(cfg=cfg, items=items, prompt="sample", tools=[{"type": "function", "name": "echo"}],
                                meta={"session_id": "fixture-session"}, _compacting=compact)
            orig = providers.imagefiles.outgoing
            try:
                providers.imagefiles.outgoing = lambda ag, _: ag.items
                expected = providers.Responses().body(a, plan)
            finally:
                providers.imagefiles.outgoing = orig
            spec = {"model": cfg["model"], "account_routes": list(map(list, cfg["accounts"].items())),
                    "prompt": a.prompt, "items": items, "tools": a.tools, "effort": cfg["reasoning_effort"],
                    "stream": cfg["stream"], "plan": plan, "compacting": compact, "summary": cfg["reasoning_summary"],
                    "service_tier": cfg["service_tier"], "cache_enabled": cfg["prompt_cache_key"],
                    "session_id": a.meta["session_id"], "parallel_tool_calls": cfg["parallel_tool_calls"],
                    "max_output_tokens": int(cfg["max_output_tokens"]) if cfg["max_output_tokens"] and not plan else None}
            self.assertEqual(native(spec), expected)

    def test_invalid_request_is_rejected(self):
        p = subprocess.run([str(BIN), "build-responses-request"], input='{"items":[5]}', text=True,
                           capture_output=True, env={"PATH": ""}, timeout=5)
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(p.stdout, "")

    def test_plan_independent(self):
        body = native({"model":"gpt-6.3-astra","plan":True,"stream":False,"max_output_tokens":100,
                       "cache_enabled":False,"items":[{"type":"function_call_output","id":"keep","output":"hi"}]})
        self.assertEqual(body, {"model":"gpt-6.3-astra","instructions":"","input":[{"type":"function_call_output","id":"keep","output":"hi"}],
                                "tools":[],"parallel_tool_calls":True,"reasoning":{"effort":"medium"},"store":False,
                                "include":["reasoning.encrypted_content"],"stream":True})


if __name__ == "__main__":
    # Native CLI subprocesses run in empty PATH; the reference must be unaccelerated.
    if os.environ.get("RUST_ANYTHING_MODE") != "old":
        sys.exit("Set RUST_ANYTHING_MODE=old")
    unittest.main()
