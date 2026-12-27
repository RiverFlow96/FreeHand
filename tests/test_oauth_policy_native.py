"""Registration decision parity and copied-runtime safety."""
import importlib.util
import random
import shutil
import sys

from freehand.runtime import oauth_policy


def test_issued_registration_never_changes_when_reauthenticating():
    assert oauth_policy.registration_client("fixture-existing", "") == "fixture-existing"
    assert oauth_policy.registration_client("fixture-existing", "fixture-existing") == "fixture-existing"
    assert oauth_policy.registration_client("fixture-existing", "fixture-other") == ""
    assert oauth_policy.registration_client("", "dynamic_agent_client") == ""
    assert oauth_policy.registration_client("", "fixture-other") == "fixture-other"


def test_original_login_registration_decision_matches():
    def reference(registered, issued):
        # The pre-port auth.login branch: validate supplied ID only on re-auth.
        if registered:
            if issued and issued != registered:
                return ""
            issued = registered
        elif not issued or issued == "dynamic_agent_client":
            return ""
        return issued
    rng = random.Random(42631)
    pool = ["", "dynamic_agent_client", "fixture-new", "fixture-旧", "🕊"]
    pool += ["fixture-" + "".join(rng.choices("ab019β", k=15)) for _ in range(70)]
    for i in range(500):
        registered = rng.choice(pool)
        returned = registered if i % 3 == 0 else rng.choice(pool)
        assert oauth_policy.registration_client(registered, returned) == reference(registered, returned)


def test_copied_runtime_needs_no_bridge(tmp_path, monkeypatch):
    path = tmp_path / "oauth_policy.py"
    shutil.copy2(oauth_policy.__file__, path)
    monkeypatch.setenv("RUST_ANYTHING_MODE", "new")
    monkeypatch.delitem(sys.modules, "oauth_policy_rs", raising=False)
    spec = importlib.util.spec_from_file_location("oauth_policy", path)
    original = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(original)
    assert original.registration_client("fixture-registered", "") == "fixture-registered"
    assert "oauth_policy_rs" not in sys.modules
