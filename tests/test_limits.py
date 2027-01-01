"""Plan limits: the Codex app server is a scripted stand-in; nothing here reaches a real service."""
import json
import os
import stat
import sys

import pytest

import test_workbench
from freehand import limits

client = test_workbench.client          # the fixture, under its own name here
get = test_workbench.get

FAKE = '''#!{python}
import json, sys
reply = json.loads({reply!r})
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "account/rateLimits/read":
        print(json.dumps({{"id": msg["id"], **reply}}), flush=True)
    else:
        print(json.dumps({{"method": "noise"}}), flush=True)      # notifications arrive between replies
        print(json.dumps({{"id": msg["id"], "result": {{}}}}), flush=True)
'''
SNAPSHOT = {"limitId": "codex", "planType": "plus",
            "primary": {"usedPercent": 4, "windowDurationMins": 300, "resetsAt": 1796487151},
            "secondary": {"usedPercent": 41.5, "windowDurationMins": 10080, "resetsAt": 1797074431}}


@pytest.fixture()
def codex(tmp_path, monkeypatch):
    def install(reply):
        path = tmp_path / "bin" / "codex"
        path.parent.mkdir(exist_ok=True)
        path.write_text(FAKE.format(python=sys.executable, reply=json.dumps(reply)), encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR)
        monkeypatch.setenv("PATH", str(path.parent) + os.pathsep + os.environ["PATH"])
    limits._cache.clear()
    yield install
    limits._cache.clear()


@pytest.mark.skipif(os.name == "nt", reason="the stand-in is a script with a shebang line")
def test_chatgpt_limits_come_from_the_codex_app_server(codex):
    codex({"result": {"rateLimits": {}, "rateLimitsByLimitId": {"codex": SNAPSHOT}}})
    found = limits.read("chatgpt")
    assert found["state"] == "ok" and found["plan"] == "plus" and found["source"] == "Codex CLI"
    assert found["service"] == "ChatGPT plan"           # the name a session on this plan has: how the page pairs them
    assert found["windows"] == [
        {"id": "primary", "used_percent": 4.0, "minutes": 300, "resets_at": 1796487151.0},
        {"id": "secondary", "used_percent": 41.5, "minutes": 10080, "resets_at": 1797074431.0}]
    codex({"error": {"code": -32603, "message": "should not be asked again within the cache time"}})
    assert limits.read("chatgpt") is found
    assert limits.read("chatgpt", fresh=True)["state"] == "error"


@pytest.mark.skipif(os.name == "nt", reason="the stand-in is a script with a shebang line")
def test_an_expired_codex_sign_in_asks_for_a_login(codex):
    codex({"error": {"code": -32603, "message": "failed to fetch codex rate limits: 401 Unauthorized; body=..."}})
    found = limits.read("chatgpt")
    assert found["state"] == "signed_out" and found["login"] == "codex login" and "windows" not in found


def test_without_codex_the_row_says_how_to_get_it(monkeypatch):
    limits._cache.clear()
    monkeypatch.setattr(limits, "find_codex", lambda: None)
    found = limits.read("chatgpt", fresh=True)
    assert found["state"] == "missing" and found["install"] == "npm install -g @openai/codex"
    assert found["manage"] == "https://chatgpt.com/settings/usage"
    assert limits.read("anthropic") is None             # nothing reports it, so nothing is shown


def test_limits_lists_only_services_in_use_that_can_report(client, monkeypatch):
    limits._cache.clear()
    monkeypatch.setattr(limits, "find_codex", lambda: None)
    rows = [{"id": "chatgpt", "name": "ChatGPT", "present": False}, {"id": "anthropic", "name": "Anthropic",
                                                                   "present": True}]
    monkeypatch.setattr(client.hub, "credentials", lambda: rows)
    assert get(client, "limits")[1] == {"items": []}
    rows[0]["present"] = True
    items = get(client, "limits")[1]["items"]
    assert [(r["id"], r["name"], r["state"]) for r in items] == [("chatgpt", "ChatGPT", "missing")]


@pytest.mark.skipif(os.name == "nt", reason="the stand-in is a script with a shebang line")
def test_install_runs_the_fixed_npm_command_only_when_confirmed(client, tmp_path, monkeypatch):
    bin_dir, log = tmp_path / "bin", tmp_path / "npm.log"
    bin_dir.mkdir()
    npm = bin_dir / "npm"                   # "installs" by writing a codex next to itself, and records its arguments
    npm.write_text(f"#!{sys.executable}\nimport sys, pathlib\npathlib.Path({str(log)!r}).write_text(' '.join("
                   f"sys.argv[1:]))\nc = pathlib.Path({str(bin_dir / 'codex')!r})\nc.write_text('#!/bin/sh\\n')\n"
                   "c.chmod(0o755)\n", encoding="utf-8")
    npm.chmod(0o755)
    monkeypatch.setenv("PATH", str(bin_dir))
    monkeypatch.setattr(limits.Path, "home", lambda: tmp_path)
    limits._cache.clear()
    assert limits.read("chatgpt")["can_install"] is True
    post = test_workbench.post
    assert post(client, "limits-install", service="chatgpt")[0] == 400 and not log.exists()
    assert post(client, "limits-install", service="chatgpt; rm -rf ~", confirm=True)[1]["ok"] is False
    assert not log.exists()
    assert post(client, "limits-install", service="chatgpt", confirm=True)[1]["ok"] is True
    assert log.read_text() == "install -g @openai/codex"
    assert limits.find_codex() == str(bin_dir / "codex") and "chatgpt" not in limits._cache


def test_the_sidebar_names_the_service_in_use(monkeypatch, tmp_path):
    from freehand import ui
    monkeypatch.setenv("FREEHAND_HOME", str(tmp_path))
    assert ui.service_text({"provider": "anthropic"}) == "Anthropic API"
    for cfg in ({"provider": "anthropic", "api_base": "http://127.0.0.1:4000"},     # one gateway, three APIs
                {"provider": "openai-responses", "api_base": "http://127.0.0.1:4000/v1"},
                {"provider": "openai-chat", "api_base": "http://127.0.0.1:4000/v1"}):
        assert ui.service_text(cfg) == "127.0.0.1:4000"
    assert ui.service_text({"provider": "copilot"}) == "GitHub Copilot"
    assert ui.service_text({"provider": "openai-responses", "auth": "api_key"}) == "OpenAI API"
    assert ui.service_text({"provider": "openai-responses", "auth": "auto"}, "chatgpt") == "ChatGPT plan"
    assert ui.service_text({"provider": "openai-chat", "api_base": "https://llm.example/v1"}) == "llm.example"
    assert ui.service_text({"provider": "openai-chat"}) == "No service set"


def test_usage_rows_say_which_service_and_whether_a_plan_paid(client):
    from freehand import ui
    from test_no_project import record
    sid = test_workbench.create(client, True)
    c = client.hub.controller(sid)
    record(c.dir, "A task", 1)

    def row():
        return next(r for r in get(client, "usage")[1]["items"] if r["id"] == sid)
    config = json.loads((c.dir / "config.json").read_text(encoding="utf-8"))
    assert row()["service"] == ui.service_text(config) and row()["plan"] is (row()["service"] in ui.PLAN_SERVICES)
    c.agent.meta["auth"] = "chatgpt"                    # as after a call signed with the ChatGPT sign-in
    c.agent.save_meta()
    config.update(provider="openai-responses", api_base="https://api.openai.com/v1")
    (c.dir / "config.json").write_text(json.dumps(config), encoding="utf-8")
    assert (row()["service"], row()["plan"]) == ("ChatGPT plan", True)


def test_account_match_is_only_a_status_and_mismatch_hides_quota(monkeypatch):
    monkeypatch.setattr(limits, "find_codex", lambda: "fake-codex")
    account = {"email": "local@example.invalid", "subject": "private-subject"}
    monkeypatch.setattr(limits, "_active_chatgpt", lambda: account)
    identity = {"result": {"account": {"type": "chatgpt", "email": "LOCAL@example.invalid"}}}
    monkeypatch.setattr(limits, "_rpc", lambda *args: [identity, {"result": {"rateLimits": SNAPSHOT}}])
    value = limits.chatgpt()
    assert value["state"] == "ok" and value["account_match"] == "email"
    assert "example.invalid" not in json.dumps(value) and "private-subject" not in json.dumps(value)
    identity["result"]["account"]["email"] = "another@example.invalid"
    value = limits.chatgpt()
    assert value["state"] == "account_mismatch" and "windows" not in value
    assert "example.invalid" not in json.dumps(value)
    identity["result"]["account"] = None
    assert limits.chatgpt()["account_match"] == "unknown"


def test_cache_is_invalidated_when_freehand_account_changes(monkeypatch):
    account = {"email": "a@example.invalid", "subject": "a"}
    calls = []
    monkeypatch.setattr(limits, "_active_chatgpt", lambda: account)
    monkeypatch.setitem(limits.READERS, "chatgpt",
                        lambda: calls.append(account["subject"]) or {"state": "ok", "windows": []})
    limits._cache.clear()
    try:
        assert limits.read("chatgpt") is limits.read("chatgpt")
        account["subject"] = "b"
        limits.read("chatgpt")
        assert calls == ["a", "b"]
    finally:
        limits._cache.clear()


def test_windows_are_clamped_without_inventing_missing_or_invalid_data():
    assert limits._codex_windows({"primary": {"usedPercent": 104},
                                  "secondary": {"usedPercent": float("nan")}}) == [
        {"id": "primary", "used_percent": 100.0, "minutes": None, "resets_at": None}]
    assert limits._codex_windows({"primary": {"usedPercent": True}}) == []


def test_quota_targets_first_party_provider_without_inference(monkeypatch):
    calls = []
    monkeypatch.setattr(limits, "find_codex", lambda: "test-codex")
    monkeypatch.setattr(limits, "_active_chatgpt", lambda: {"email": "owner@example.invalid"})
    def rpc(command, methods, timeout):
        calls.append((command, methods, timeout))
        return [{"result": {"account": {"type": "chatgpt", "email": "owner@example.invalid"}}},
                {"result": {"rateLimits": SNAPSHOT}}]
    monkeypatch.setattr(limits, "_rpc", rpc)
    result = limits.chatgpt()
    assert result["state"] == "ok"
    assert calls == [(["test-codex", "-c", 'model_provider="openai"', "app-server"],
                      [("account/read", {"refreshToken": True}), ("account/rateLimits/read", None)],
                      limits.CODEX_TIMEOUT_S)]


def test_no_gateway_or_model_bucket_is_mistaken_for_shared_quota(monkeypatch):
    monkeypatch.setattr(limits, "find_codex", lambda: "test-codex")
    monkeypatch.setattr(limits, "_active_chatgpt", lambda: {"email": "owner@example.invalid"})
    response = {"result": {"rateLimitsByLimitId": {"codex": {"planType": "plus"},
                                                  "model_extra": SNAPSHOT},
                           "rateLimits": {**SNAPSHOT, "limitId": "gateway"}}}
    identity = {"result": {"account": {"type": "chatgpt", "email": "owner@example.invalid"}}}
    monkeypatch.setattr(limits, "_rpc", lambda *args: [identity, response])
    assert limits.chatgpt()["diagnostic"] == "no_windows"
    # Older app-server responses can provide the actual shared data in the legacy field.
    response["result"]["rateLimits"] = SNAPSHOT
    assert limits.chatgpt()["windows"][0]["used_percent"] == 4


@pytest.mark.parametrize("error,diagnostic", [
    ({"code": -32600, "data": {"reason": "usageUnavailable"}}, "provider_unavailable"),
    ({"code": -32601}, "method_unavailable"),
    ({"message": "401 unauthorized: private token"}, "login_required"),
    ({"message": "403 refused: private token"}, "forbidden"),
    ({"message": "429: private token"}, "rate_limited"),
    ({"message": "connection timed out: private token"}, "network"),
    ({"message": "unexpected private token"}, "rpc_error"),
])
def test_failure_details_are_actionable_without_exposing_provider_bodies(monkeypatch, error, diagnostic):
    monkeypatch.setattr(limits, "find_codex", lambda: "test-codex")
    monkeypatch.setattr(limits, "_rpc", lambda *args: [{"result": {}}, {"error": error}])
    found = limits.chatgpt()
    assert found["diagnostic"] == diagnostic and found["detail"]
    assert "private token" not in json.dumps(found)
    assert "windows" not in found


@pytest.mark.skipif(os.name == "nt", reason="the stand-in is a script with a shebang line")
def test_stdio_read_retries_only_a_parameter_schema_error(tmp_path, monkeypatch, isolated_home):
    exe = tmp_path / "codex"
    exe.write_text(f"#!{sys.executable}\n" + '''
import json, sys
for line in sys.stdin:
    call = json.loads(line)
    if "id" not in call:
        continue
    if call["method"] == "account/rateLimits/read" and "params" not in call:
        result = {"error": {"code": -32602, "message": "missing params"}}
    else:
        result = {"result": {"method": call["method"], "params": call.get("params")}}
    print(json.dumps({"id": call["id"], **result}), flush=True)
''')
    exe.chmod(0o755)
    output = limits._rpc([str(exe)], [("account/read", {"refreshToken": True}),
                                      ("account/rateLimits/read", None)], 5)
    assert output[1]["result"]["params"] == {}
    assert output[1]["id"] == 3


@pytest.mark.skipif(os.name == "nt", reason="Unix process group")
def test_stdio_timeout_ends_wrapper_and_descendant(tmp_path, isolated_home):
    import time
    exe = tmp_path / "codex"
    # The wrapper's child inherits stdout: killing only the wrapper would leave reply() blocked.
    exe.write_text(f"#!{sys.executable}\nimport subprocess, sys, time\n"
                   f"subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'])\ntime.sleep(30)\n")
    exe.chmod(0o755)
    started = time.monotonic()
    with pytest.raises(TimeoutError):
        limits._rpc([str(exe)], [("account/rateLimits/read", None)], 0.25)
    assert time.monotonic() - started < 5


def test_bun_codex_is_found_without_gui_path(tmp_path, monkeypatch):
    bin_dir = tmp_path / ".bun" / "bin"
    bin_dir.mkdir(parents=True)
    codex = bin_dir / "codex"
    codex.write_text("#!/bin/sh\n")
    codex.chmod(0o755)
    monkeypatch.setattr(limits.Path, "home", lambda: tmp_path)
    monkeypatch.setattr(limits.shutil, "which", lambda _: None)
    if os.name != "nt":
        assert limits.find_codex() == str(codex)


def test_explicit_account_cache_detects_identity_change(monkeypatch):
    account = {"subject": "a", "email": "a@example.invalid"}
    monkeypatch.setattr(limits, "_active_chatgpt", lambda _: account.copy())
    checks = []
    def read(account_id):
        checks.append((account_id, account["email"]))
        return {"state": "ok", "windows": []}
    monkeypatch.setattr(limits, "chatgpt", read)
    limits._cache.clear()
    try:
        limits.read("chatgpt", account_id="a")
        account["email"] = "b@example.invalid"
        limits.read("chatgpt", account_id="a")
        assert checks == [("a", "a@example.invalid"), ("a", "b@example.invalid")]
    finally:
        limits._cache.clear()
