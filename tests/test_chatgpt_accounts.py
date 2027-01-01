"""Account-bound connections: fake credentials and fake local quota/model replies only."""
from __future__ import annotations

import json
import time

import pytest

from freehand import limits, session, ui
from freehand.runtime import auth, agent
import test_workbench as wb
from test_auth import browser
from fakes import FakeAuth
import test_web_e2e as e2e
from test_web_workbench import start

client = wb.client
chrome_page = e2e.chrome_page


@pytest.fixture()
def fake_auth(monkeypatch):
    srv = FakeAuth()
    monkeypatch.setenv("FREEHAND_AUTH_BASE", srv.url)
    yield srv
    srv.close()


def accounts():
    store = auth.Store()
    store.save({"active": "alice", "accounts": {
        "alice": {"subject": "alice", "email": "alice@example.invalid", "client_id": "app-a",
                  "access_token": "fake-access-a", "refresh_token": "fake-refresh-a",
                  "expires_at": time.time()+3600, "plan_usage": True},
        "bob": {"subject": "bob", "email": "bob@example.invalid", "client_id": "app-b",
                "access_token": "fake-access-b", "refresh_token": "fake-refresh-b",
                "expires_at": time.time()+3600, "plan_usage": True},
    }})
    return store


def add(client, name, account, default=False):
    status, data = wb.post(client, "connection", name=name, default=default,
                           config={"provider": "openai-responses", "auth": "chatgpt",
                                   "chatgpt_account": account, "model": "gpt-6.1-sol"})
    assert status == 200, data
    return data["id"]


def test_two_connections_use_distinct_credentials_and_keep_session_binding(client, monkeypatch):
    store = accounts()
    a = add(client, "Alice Plus", "alice", True)
    sid_a = wb.create(client)
    b = add(client, "Bob Plus", "bob", True)
    sid_b = wb.create(client)
    ca, cb = (client.hub.controller(sid) for sid in [sid_a, sid_b])
    assert ca.agent.credentials() == ("fake-access-a", "chatgpt")
    assert cb.agent.credentials() == ("fake-access-b", "chatgpt")
    assert ca.agent.cfg["chatgpt_account"] == "alice" and cb.agent.cfg["chatgpt_account"] == "bob"
    assert ui.models_key(ca.agent.cfg) != ui.models_key(cb.agent.cfg)
    assert ca.state()["chatgpt_account"] == "alice" and cb.state()["chatgpt_account"] == "bob"
    captured = []
    monkeypatch.setattr(session, "refresh_models", lambda token, *a, **kw: captured.append(token) or [{"slug":"gpt-x"}])
    assert ui._fetch_models(ca.agent.cfg) == ["gpt-x"]
    assert ui._fetch_models(cb.agent.cfg) == ["gpt-x"]
    assert captured == ["fake-access-a", "fake-access-b"]
    # Global default changes, but neither existing bound session changes accounts.
    data = store.load()
    data["active"] = "bob"
    store.save(data)
    assert ca.agent.credentials()[0] == "fake-access-a"
    assert wb.post(client, "connection", id=a, operation="activate")[0] == 200
    assert cb.agent.credentials()[0] == "fake-access-b"
    ca.configure("model", "gpt-6.1-sol", connection=b)
    assert ca.agent.credentials()[0] == "fake-access-b"
    assert ca.agent.cfg["chatgpt_account"] == "bob"
    public = wb.get(client, "connections")[1]
    dumped = json.dumps(public)
    assert "fake-access" not in dumped and "fake-refresh" not in dumped
    assert {i["id"] for i in public["chatgpt_accounts"]} == {"alice", "bob"}
    # A disabled account never borrows another account's credential or an API key.
    data = store.load()
    data["accounts"]["bob"].pop("refresh_token")
    store.save(data)
    store.set_api_key("OPENAI_API_KEY", "fake-key")
    with pytest.raises(auth.NeedLogin):
        ca.agent.credentials()
    assert session.credentials_problem(ca.agent.cfg)
    assert not any(c.agent.meta["model_calls"] for c in (ca, cb))


def test_bound_token_cannot_go_to_custom_endpoint(client):
    accounts()
    base = {"provider":"openai-responses", "auth":"chatgpt", "chatgpt_account":"alice"}
    for bad in [{**base, "api_base":"https://proxy.example/v1"}, {**base,"auth":"auto"}, {**base,"chatgpt_account":"unknown"}]:
        assert wb.post(client, "connection", name="Bad", config=bad)[0] in (400,409)
    cid = add(client, "Alice Plus", "alice", True)
    c = client.hub.controller(wb.create(client))
    assert cid and c.agent.credentials()[0] == "fake-access-a"
    c.agent.cfg["api_base"] = "https://proxy.example/v1"
    assert not agent.plan_signs(c.agent.cfg)
    with pytest.raises(auth.AuthError):
        c.agent.credentials()


def test_add_second_login_preserves_legacy_default(fake_auth, client):
    store = accounts()
    seen = {}
    record, _ = auth.login(store, new_account=True, keep_active=True, port=0,
                           open_browser=browser(fake_auth, seen=seen), notify=lambda _: None)
    assert record["subject"] == "user-1" and store.load()["active"] == "alice"
    assert set(store.load()["accounts"]) == {"alice", "bob", "user-1"}
    assert seen["client_id"] == "dynamic_agent_client" and "login_hint" not in seen
    assert auth.Store(account="user-1").access_token() == "access-1"
    assert store.access_token() == "fake-access-a"


def test_refresh_is_scoped_to_bound_account(client, monkeypatch):
    store = accounts()
    data = store.load()
    data["accounts"]["bob"]["expires_at"] = 1
    store.save(data)
    forms = []
    monkeypatch.setattr(auth, "post_form", lambda url, fields, timeout=60:
                        forms.append(fields) or {"access_token":"new-b","refresh_token":"refresh-new-b","expires_in":3600,
                                                 "scope":auth.PLAN_SCOPE})
    assert auth.Store(account="bob").access_token() == "new-b"
    assert forms[0]["refresh_token"] == "fake-refresh-b"
    assert store.access_token() == "fake-access-a" and store.load()["accounts"]["alice"]["refresh_token"] == "fake-refresh-a"
    assert auth.Store(account="bob").active()["refresh_token"] == "refresh-new-b"


def test_quota_is_only_shown_for_the_matched_bound_account(client, monkeypatch):
    accounts()
    add(client, "Alice", "alice", True)
    sid_a = wb.create(client)
    add(client, "Bob", "bob", True)
    sid_b = wb.create(client)
    monkeypatch.setattr(limits, "find_codex", lambda: "fake-codex")
    monkeypatch.setattr(limits, "_rpc", lambda *args: [
        {"result": {"account": {"email": "alice@example.invalid"}}},
        {"result": {"rateLimits": {"primary": {"usedPercent": 10,"windowDurationMins": 300}}}},
    ])
    limits._cache.clear()
    try:
        a = wb.get(client, "limits", sid_a)[1]["items"][0]
        b = wb.get(client, "limits", sid_b)[1]["items"][0]
        assert a["state"] == "ok" and a["windows"][0]["used_percent"] == 10
        assert b["state"] == "account_mismatch" and "windows" not in b
        assert "example.invalid" not in json.dumps([a,b])
    finally:
        limits._cache.clear()


def test_browser_can_choose_second_account_and_keeps_existing_session(client, chrome_page, monkeypatch):
    accounts()
    monkeypatch.setattr(limits, "find_codex", lambda: None)
    a = add(client, "Alice Plus", "alice", True)
    b = add(client, "Bob Plus", "bob")
    sid = wb.create(client)
    monkeypatch.setattr(ui, "models_now", lambda cfg: ["gpt-6.1-sol"])
    monkeypatch.setattr(ui, "list_models", lambda cfg: ["gpt-6.1-sol"])
    start(chrome_page, client, sid)
    chrome_page.eval("void openSettings('account')")
    chrome_page.wait_for(f"Boolean(document.querySelector('.model-conn[data-connection=\"{b}\"]'))")
    chrome_page.eval(f"document.querySelector('.model-conn[data-connection=\"{b}\"]').click()")
    chrome_page.wait_for("Boolean(document.querySelector('select[aria-label=\"ChatGPT account\"]'))")
    assert chrome_page.eval("document.querySelector('select[aria-label=\"ChatGPT account\"]').value") == "bob"
    assert "bob@example.invalid" in chrome_page.eval("document.querySelector('select[aria-label=\"ChatGPT account\"]').textContent")
    assert chrome_page.eval("Boolean([...document.querySelectorAll('button')].find(b=>b.textContent==='Sign in to another account'))")
    assert client.hub.controller(sid).agent.cfg["connection_id"] == a
    assert client.hub.controller(sid).agent.meta["model_calls"] == 0
    assert not chrome_page.exceptions


def test_browser_new_account_signin_creates_bound_connection(client, chrome_page, monkeypatch):
    store = accounts()
    monkeypatch.setattr(limits, "find_codex", lambda: None)
    add(client, "Alice Plus", "alice", True)
    sid = wb.create(client)
    started = []
    def sign_in(**opts):
        started.append(opts)
        data = store.load()
        data["accounts"]["carol"] = {**data["accounts"]["bob"], "subject": "carol",
            "email": "carol@example.invalid", "access_token": "fake-access-c", "refresh_token": "fake-refresh-c"}
        store.save(data)
        return {"service": "chatgpt", "done": True, "account": "carol"}
    monkeypatch.setattr(client.hub, "sign_in", sign_in)
    monkeypatch.setattr(ui, "models_now", lambda cfg: ["gpt-6.1-sol"])
    monkeypatch.setattr(ui, "list_models", lambda cfg: ["gpt-6.1-sol"])
    start(chrome_page, client, sid)
    chrome_page.eval("void openSettings('account')")
    chrome_page.wait_for("Boolean(document.querySelector('.models-simple .model-conn'))")
    chrome_page.eval("[...document.querySelectorAll('.models-simple button')].find(b=>b.textContent==='Add connection').click()")
    chrome_page.wait_for("Boolean(document.querySelector('.service-tile[data-service=chatgpt]'))")
    chrome_page.eval("document.querySelector('.service-tile[data-service=chatgpt]').click()")
    chrome_page.wait_for("Boolean(document.querySelector('select[aria-label=\"ChatGPT account\"]'))")
    chrome_page.eval("[...document.querySelectorAll('.models-simple button')].find(b=>b.textContent==='Sign in to another account').click()")
    chrome_page.wait_for("Boolean(document.querySelector('.model-conn.open'))")
    assert started == [{"new_account": True, "account": None}]
    assert store.load()["active"] == "alice"
    profiles = session.read_settings()["connections"]
    assert any(p["config"].get("chatgpt_account") == "carol" for p in profiles.values())
    assert client.hub.controller(sid).agent.credentials()[0] == "fake-access-a"
    assert not chrome_page.exceptions


def test_quota_rejects_stale_account_selection_for_bound_session(client, monkeypatch):
    accounts()
    add(client, "Alice", "alice", True)
    sid = wb.create(client)
    add(client, "Bob", "bob", True)
    def forbidden(*args, **kwargs):
        pytest.fail("stale selection must not read any quota")
    monkeypatch.setattr(limits, "read", forbidden)
    code, _ = client.request(f"/api/workbench/limits?session={sid}&account=bob")
    assert code == 409
