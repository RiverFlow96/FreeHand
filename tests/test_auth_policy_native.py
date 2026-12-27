"""Gated pure routing without reading real credentials or any network."""
import importlib.util
import os
import shutil

import pytest
from freehand.runtime import auth_policy, agent, providers


def test_short_circuit_no_unrelated_store_or_key(monkeypatch):
    def forbidden(*args,**kwargs):raise AssertionError("unexpected key/store read")
    monkeypatch.setattr(agent._auth,"Store",forbidden)
    monkeypatch.setattr(agent._providers,"api_key",forbidden)
    assert not agent.plan_signs({"provider":"anthropic","auth":"auto"})
    assert not agent.plan_signs({"api_base":"https://example.invalid/v1","auth":"auto"})
    assert not agent.plan_signs({"provider":"openai-responses","auth":"chatgpt","chatgpt_account":"fixture-user","api_base":"https://example.invalid"})
    assert agent.plan_signs({"provider":"openai-responses","auth":"chatgpt","chatgpt_account":"fixture-user"})
    assert providers.key_env({"api_base":"https://example.invalid"},providers.Responses()) is None
    assert providers.key_env({"api_base":"https://example.invalid","api_key_env":"FIXTURE_KEY"},providers.Responses())=="FIXTURE_KEY"


def test_refresh_margin_and_rotation_decision():
    ready={"has_refresh":True,"explicit":True,"plan_usage":True,"now":1000,"expires_at":1300}
    assert auth_policy.refresh_decision(ready)=="refresh"
    assert auth_policy.refresh_decision({**ready,"expires_at":1300.01})=="reuse"
    assert auth_policy.refresh_decision({**ready,"expires_at":2000,"force":True,"locked":False})=="refresh"
    assert auth_policy.refresh_decision({**ready,"expires_at":2000,"force":True,"locked":True,"same_access":False})=="reuse"
    assert auth_policy.refresh_decision({**ready,"plan_usage":False})=="login"


def test_scope_fallback_and_terminal_error():
    assert auth_policy.token_metadata({"scope":"","old_scopes":["openid","chatgpt.tokens.use.direct"],"now":1000,"expires_in":60})=={"scopes":["openid","chatgpt.tokens.use.direct"],"plan_usage":True,"expires_at":1060}
    assert not auth_policy.token_metadata({"scope":"openid","old_scopes":["chatgpt.tokens.use.direct"],"now":1000,"expires_in":60})["plan_usage"]
    assert auth_policy.terminal_refresh("refresh_token_reused")
    assert not auth_policy.terminal_refresh("temporarily_unavailable")
    with pytest.raises(ValueError,match="numbers"):
        auth_policy.refresh_decision({"has_refresh":True,"now":"bad"})


def test_strict_bridge_and_standalone(tmp_path):
    if os.environ.get("RUST_ANYTHING_MODE")=="new":
        for name in ["plan_signs","key_name","refresh_decision","terminal_refresh","token_metadata"]:
            assert getattr(auth_policy,name).__module__.startswith("auth_policy_rs")
    path=tmp_path/"auth_policy.py";shutil.copy2(auth_policy.__file__,path)
    spec=importlib.util.spec_from_file_location("auth_policy",path);module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    assert module.plan_signs.__module__=="auth_policy"
    assert not module.plan_signs({"provider":"anthropic"})
