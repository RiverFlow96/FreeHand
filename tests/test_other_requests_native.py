"""Production request body regression tests; no provider calls."""
import copy
import importlib.util
import os
import shutil
from types import SimpleNamespace

import pytest

from freehand.runtime import providers, other_requests


TOOLS = [{"type":"function","name":"echo","description":"fixture","parameters":{"type":"object"}}]


def agent(model, base, items, **cfg):
    return SimpleNamespace(cfg={"model":model,"api_base":base,**cfg},prompt="fixture 🦀",
                           items=copy.deepcopy(items),tools=copy.deepcopy(TOOLS),meta={})


def test_mistral_tool_ids_stable_unique_and_gap_repair(monkeypatch):
    items = [{"role":"assistant","content":None,"tool_calls":[{"id":"call-99999999","function":{"name":"echo","arguments":"{}"}},
                                                               {"id":"call_99999999","function":{"name":"echo","arguments":"{}"}}]},
             {"role":"tool","tool_call_id":"call-99999999","content":"one"},
             {"role":"tool","tool_call_id":"call_99999999","content":"two"},{"role":"user","content":"then"}]
    a = agent("mistral-large-4","https://api.mistral.ai/v1",items,reasoning_effort="high")
    monkeypatch.setattr(providers.imagefiles,"outgoing",lambda ag,_:ag.items)
    b=providers.Chat().body(a)
    m=b["messages"]
    ids=[t["id"] for t in m[1]["tool_calls"]]
    assert len(set(ids))==2 and all(len(i)==9 and i.isalnum() for i in ids)
    assert [m[2]["tool_call_id"],m[3]["tool_call_id"]]==ids
    assert m[4]=={"role":"assistant","content":"Done."}
    assert b["tools"]==[{"type":"function","function":{"name":"echo","description":"fixture","parameters":{"type":"object"}}}]
    assert b["reasoning_effort"]=="high"
    assert a.items==items


def test_chat_compatible_normalization_and_openrouter_cache(monkeypatch):
    content=[{"type":"input_text","text":"hola"},{"type":"input_image","image_url":{"image_url":{"url":"https://example.test/fixture","detail":"high"}}},
             {"type":"image","source":{"type":"base64","media_type":"image/png","data":"fixture"}},{"type":"image_url","image_url":None}]
    a=agent("anthropic/claude-opus-5","https://openrouter.ai/api/v1",[{"role":"user","content":content}],reasoning_effort="low",
            stream=True,request_extra={"temperature":0.3,"reasoning":{"effort":"high"}})
    monkeypatch.setattr(providers.imagefiles,"outgoing",lambda ag,_:ag.items)
    b=providers.Chat().body(a)
    assert b["reasoning"]=={"effort":"high"}
    assert b["temperature"]==0.3
    assert b["messages"][0]["content"][0]["cache_control"]=={"type":"ephemeral"}
    blocks=b["messages"][1]["content"]
    assert blocks[0]=={"type":"text","text":"hola"}
    assert blocks[1]["image_url"]=={"url":"https://example.test/fixture","detail":"high"}
    assert blocks[2]["image_url"]["url"]=="data:image/png;base64,fixture"
    assert blocks[3]["type"]=="text" and blocks[3]["cache_control"]=={"type":"ephemeral"}
    assert a.items[0]["content"]==content


@pytest.mark.parametrize("setting",["auto","on","off"])
def test_deepseek_reasoning_history(monkeypatch,setting):
    a=agent("deepseek-v4-pro","https://api.deepseek.com/v1",[{"role":"assistant","content":None,"tool_calls":[{"id":"x","function":{"name":"echo"}}],"reasoning":"previous"},
                                                          {"role":"tool","tool_call_id":"x","content":[{"type":"output_text","text":"result"}]}],reasoning_effort="high",send_reasoning=setting)
    monkeypatch.setattr(providers.imagefiles,"outgoing",lambda ag,_:ag.items)
    b=providers.Chat().body(a)
    assert b["thinking"]=={"type":"enabled"}
    assert b["reasoning_effort"]=="high"
    assert b["messages"][2]["content"]=="result"
    assert ("reasoning_content" in b["messages"][1]) is (setting!="off")
    if setting!="off":assert b["messages"][1]["reasoning_content"]=="previous"


@pytest.mark.parametrize("model,has_system,old",[("claude-3-5-sonnet",False,True),("gw-claude-opus-5",True,False),("claude-sonnet-6-5",True,False)])
@pytest.mark.parametrize("effort",["off","high"])
def test_anthropic_full_body(monkeypatch,model,has_system,old,effort):
    items=[
        {"role":"assistant","content":[{"type":"thinking","thinking":"incomplete"},{"type":"thinking","thinking":"kept","signature":"signed-fixture"},
                                       {"type":"redacted_thinking"},{"type":"text","text":""},{"type":"tool_use","id":"a","name":"echo","input":{}}]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":"a"}]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":"b","content":"b"}]},
        {"role":"system","content":"mid"},
        {"role":"assistant","content":[{"type":"text","text":"ok"}]},
        {"role":"system","content":"not before assistant"},{"role":"user","content":"hello"}
    ]
    a=agent(model,"https://api.anthropic.com",items,reasoning_effort=effort,reasoning_summary=True,parallel_tool_calls=False)
    monkeypatch.setattr(providers.imagefiles,"outgoing",lambda ag,_:ag.items)
    b=providers.Anthropic().params(a)
    assert b["max_tokens"]==(64000 if old else 128000)
    assert b["tools"]==[{"name":"echo","description":"fixture","input_schema":{"type":"object"},"eager_input_streaming":True}]
    assert b["cache_control"]=={"type":"ephemeral"}
    assert b["tool_choice"]=={"type":"auto","disable_parallel_tool_use":True}
    assert b["messages"][0]["content"]==[items[0]["content"][1],items[0]["content"][4]]
    assert len(b["messages"][1]["content"])==2
    assert b["messages"][2]["role"]==("system" if has_system else "user")
    assert b["messages"][4]["role"]=="user"
    assert a.items==items
    if old:assert "thinking" not in b and "output_config" not in b
    elif effort=="off":assert b["thinking"]=={"type":"disabled"} and "output_config" not in b
    else:assert b["thinking"]=={"type":"adaptive","display":"summarized"} and b["output_config"]=={"effort":"high"}


def test_host_bridge_strict():
    if os.environ.get("RUST_ANYTHING_MODE")=="new":
        for name in ("build_chat_request","build_anthropic_request","anthropic_history"):
            assert getattr(other_requests,name).__module__.startswith("other_requests_rs")


def test_copied_runtime_stdlib(tmp_path):
    path=tmp_path/"other_requests.py";shutil.copy2(other_requests.__file__,path)
    s=importlib.util.spec_from_file_location("other_requests",path);m=importlib.util.module_from_spec(s);s.loader.exec_module(m)
    assert m.build_chat_request.__module__=="other_requests"
    assert m.build_anthropic_request({})["max_tokens"]==128000


def test_legacy_request_extra_pairs(monkeypatch):
    a=agent("gpt-6.3-astra","https://api.openai.com",[],request_extra=[["temperature",0.3],["stream",False]])
    monkeypatch.setattr(providers.imagefiles,"outgoing",lambda ag,_:ag.items)
    body=providers.Chat().body(a)
    assert body["temperature"]==0.3 and body["stream"] is False
