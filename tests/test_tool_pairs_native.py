import importlib.util
from pathlib import Path
from freehand.runtime import providers,tool_pairs


def test_pure_tool_pairs_and_provider_integration(monkeypatch):
    assert tool_pairs.unanswered_ids(["a",None,"b","a"],[None,"b"])==["a","a"]
    original=tool_pairs.unanswered_ids
    if __import__("os").environ.get("RUST_ANYTHING_MODE")=="new":
        assert original.__module__.startswith("tool_pairs_rs")
    invoked=[]
    def spy(calls,answered):
        invoked.append((calls,answered))
        return original(calls,answered)
    monkeypatch.setattr(tool_pairs,"unanswered_ids",spy)
    assert providers.Responses().open_calls([{"type":"function_call","call_id":"x"}])==["x"]
    assert providers.Chat().open_calls([{"role":"assistant","tool_calls":[{"id":"y"}]}])==["y"]
    assert providers.Anthropic().open_calls([{"role":"assistant","content":[{"type":"tool_use","id":"z"}]}])==["z"]
    assert len(invoked)==3


def test_copied_runtime_is_stdlib_only(monkeypatch):
    monkeypatch.setenv("RUST_ANYTHING_MODE","new")
    spec=importlib.util.spec_from_file_location("standalone_tool_pairs",Path(tool_pairs.__file__))
    mod=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    assert mod.unanswered_ids.__module__=="standalone_tool_pairs"
    assert mod.unanswered_ids(["a","b"],["b"])==["a"]
