"""Independent behavior and temporary bridge checks for actual Responses.body."""
import copy
import importlib.util
import os
import shutil
from types import SimpleNamespace

import pytest

from freehand.runtime import providers, responses_request


def agent(**cfg):
    return SimpleNamespace(
        cfg={"model": "gw-gpt-6.3-astra", "accounts": {"gw-": "team-a"}, **cfg},
        prompt="fixture instrucciones 🦀",
        items=[
            {"type": "message", "id": "m", "role": "user", "content": [{"type": "input_text", "text": "hola"}]},
            {"type": "reasoning", "id": "dropped", "summary": []},
            {"type": "reasoning", "id": "r", "encrypted_content": "fixture-ciphertext"},
            {"type": "function_call", "id": "f", "call_id": "c", "name": "echo", "arguments": "{}"},
            {"type": "function_call_output", "id": "kept", "call_id": "c", "output": "ok"},
            {"type": "reasoning_deadline", "id": "deadline"},
            {"type": "clock_call", "id": "clock"},
            {"type": "current_time_reminder"},
            {"type": "clock_call_output"},
        ],
        tools=[{"type": "function", "name": "echo", "parameters": {"type": "object"}}],
        meta={"session_id": "fixture-id"},
    )


@pytest.mark.parametrize("plan", [True, False])
@pytest.mark.parametrize("effort", ["low", "high", "persistent"])
@pytest.mark.parametrize("compacting", [True, False])
def test_production_body(monkeypatch, plan, effort, compacting):
    a = agent(reasoning_effort=effort, stream=False, max_output_tokens="4096",
              parallel_tool_calls=False, reasoning_summary="auto", service_tier="default")
    a._compacting = compacting
    # Host-side image materialization belongs to the existing image subsystem.
    monkeypatch.setattr(providers.imagefiles, "outgoing", lambda ag, _: copy.deepcopy(ag.items))
    saved = copy.deepcopy(a.items)
    b = providers.Responses().body(a, plan)
    assert b["model"] == "gw/gpt-6.3-astra@team-a"
    assert b["instructions"] == a.prompt
    assert b["stream"] is plan
    assert b["store"] is False
    assert b["parallel_tool_calls"] is False
    assert b["include"] == ["reasoning.encrypted_content"]
    assert b["service_tier"] == "default"
    assert b["prompt_cache_key"] == "fixture-id"
    assert ("max_output_tokens" in b) is not plan
    if not plan:
        assert b["max_output_tokens"] == 4096
    expected_types = ["message", "reasoning", "function_call", "function_call_output"]
    if effort == "persistent":
        expected_types += ["reasoning_deadline", "clock_call", "current_time_reminder", "clock_call_output"]
    assert [x["type"] for x in b["input"]] == expected_types
    assert all("id" not in x for x in b["input"][:3])
    assert b["input"][3]["id"] == "kept"
    assert b["input"][1]["encrypted_content"] == "fixture-ciphertext"
    if effort == "persistent" and compacting:
        assert "reasoning" not in b
        assert b["tools"] == a.tools
    elif effort == "persistent":
        assert b["reasoning"] == {"experimental": {"persistent": {"deadline": "24h"}}, "summary": "auto"}
        assert b["tools"] == a.tools + [{"type": "clock"}]
    else:
        assert b["reasoning"] == {"effort": effort, "summary": "auto"}
        assert b["tools"] == a.tools
    assert a.items == saved


def test_no_cache_key_and_zero_token_string(monkeypatch):
    a = agent(prompt_cache_key=False, max_output_tokens="0")
    a.meta = {}
    monkeypatch.setattr(providers.imagefiles, "outgoing", lambda ag, _: copy.deepcopy(ag.items))
    b = providers.Responses().body(a, False)
    assert "prompt_cache_key" not in b
    assert b["max_output_tokens"] == 0


def test_gateway_precedence():
    assert providers.deployment("x-y-model", {"x-": "first", "x-y-": "second"}) == "x/y-model@first"
    assert providers.deployment("x-y-model", {"x-y-": "second", "x-": "first"}) == "x-y/model@second"
    assert providers.deployment("x-", {"x-": "first"}) == "x-"
    assert providers.deployment("x-y", {"x-": 4}) == "x/y@4"


def test_host_bridge_when_strict():
    if os.environ.get("RUST_ANYTHING_MODE") != "new":
        pytest.skip("strict native mode only")
    for name in ("build_response_request", "deployment_name"):
        assert getattr(responses_request, name).__module__.startswith("responses_request_rs")


def test_copied_runtime_remains_stdlib_only(tmp_path):
    original = responses_request.__file__
    path = tmp_path / "responses_request.py"
    shutil.copy2(original, path)
    spec = importlib.util.spec_from_file_location("responses_request", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    assert module.build_response_request.__module__ == "responses_request"
    assert module.build_response_request({"plan": True, "stream": False})["stream"] is True
