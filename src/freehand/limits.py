"""How much of a plan is left, for the services that can say.

One reader per service, keyed by the row ID of `Hub.credentials()`; a reader returns the same shape whatever is behind
it, so the page draws every service the same way and a new one is added here only:

    {"state": "ok", "plan": "plus", "source": "Codex CLI",
     "windows": [{"id": "primary", "minutes": 300, "used_percent": 4.0, "resets_at": 1796487151}]}

or a state that says why there is nothing: "missing" (the program that knows is not installed), "signed_out" or
"error", each with a `detail` the page can show. Nothing is estimated: a service without a reader has no row.

ChatGPT: the sign-in's own token cannot read the plan's limits (api.openai.com reports none, checked 2026-12-05), but
the Codex CLI can, through its app server (`account/rateLimits/read`). So that is asked, when it is installed and
signed in; its numbers are those of the account Codex is signed in to.
"""
from __future__ import annotations

import contextlib
import json
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Any, Callable

from freehand import __version__, limits_policy
from freehand.runtime import auth, osutil

CODEX_TIMEOUT_S = 30
INSTALL_TIMEOUT_S = 300
CACHE_S = 60                    # the page may be opened often; the service is asked at most this often
CODEX_INSTALL = "npm install -g @openai/codex"
CODEX_LOGIN = "codex login"

_cache: dict[tuple[str, str], tuple[float, dict[str, Any]]] = {}
_lock = threading.Lock()


def find_codex() -> str | None:
    """The Codex CLI: on PATH, or where npm puts global programs, which a server started from the desktop (with the
    short PATH of a graphical session) would not find by PATH alone."""
    found = shutil.which("codex")
    if found:
        return found
    places = [Path.home() / ".local" / "bin", Path.home() / ".bun" / "bin",
              Path.home() / ".local" / "share" / "pnpm", Path.home() / ".cargo" / "bin",
              Path("/opt/homebrew/bin"), Path("/usr/local/bin")]
    if os.name == "nt":
        places = [Path(os.environ.get("APPDATA") or Path.home() / "AppData" / "Roaming") / "npm"]
    node = shutil.which("node")
    if node:
        places.insert(0, Path(os.path.realpath(node)).parent)
    for place in places:
        if (place / _program("codex")).is_file() and os.access(place / _program("codex"), os.X_OK):
            return str(place / _program("codex"))
    return None


def _program(name: str) -> str:
    """The file npm installs for a command: a .cmd on Windows (the file without a suffix beside it is a shell script
    that Windows cannot start)."""
    return name + ".cmd" if os.name == "nt" else name


def find_npm() -> str | None:
    found = shutil.which("npm")
    if found:
        return found
    node = shutil.which("node")
    beside = Path(os.path.realpath(node)).parent / _program("npm") if node else None
    return str(beside) if beside and os.access(beside, os.X_OK) else None


def install_codex() -> dict[str, Any]:
    """Install the Codex CLI with npm, as the person asked with the page's button. The command is fixed: nothing the
    page sends becomes part of it."""
    npm = find_npm()
    if not npm:
        return {"ok": False, "detail": "npm was not found. Install Node.js first, then try again."}
    try:
        done = subprocess.run([npm, *CODEX_INSTALL.split()[1:]], capture_output=True, text=True, encoding="utf-8",
                              errors="replace", timeout=INSTALL_TIMEOUT_S, stdin=subprocess.DEVNULL)
    except subprocess.TimeoutExpired:
        return {"ok": False, "detail": "The installation did not finish in time."}
    except OSError as exc:
        return {"ok": False, "detail": str(exc)[:300]}
    tail = "\n".join((done.stderr or done.stdout or "").strip().splitlines()[-6:])[:600]
    return {"ok": done.returncode == 0 and find_codex() is not None, "detail": tail}


def _rpc(command: list[str], calls: list[tuple[str, dict[str, Any] | None]], timeout: float) -> list[dict[str, Any]]:
    """Read quota RPCs only. A timeout must terminate CLI wrappers and their child processes."""
    proc = osutil.popen(command, cwd=auth.home(), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        stderr=subprocess.DEVNULL, text=True, encoding="utf-8", errors="replace")
    expired = threading.Event()

    def stop() -> None:
        expired.set()
        osutil.kill_tree(proc)

    timer = threading.Timer(timeout, stop)
    timer.start()
    try:
        def send(obj: dict[str, Any]) -> None:
            assert proc.stdin is not None
            proc.stdin.write(json.dumps(obj) + "\n")
            proc.stdin.flush()

        def reply(want: int) -> dict[str, Any]:
            assert proc.stdout is not None
            while True:
                line = proc.stdout.readline(2_000_001)
                if expired.is_set():
                    raise TimeoutError("Codex quota request timed out.")
                if not line:
                    raise OSError("Codex app-server closed before replying.")
                if len(line) > 2_000_000:
                    raise ValueError("Codex response was too large.")
                try:
                    data = json.loads(line)
                except ValueError:
                    continue
                if isinstance(data, dict) and data.get("id") == want:
                    return data

        send({"id": 0, "method": "initialize", "params": {"clientInfo": {
            "name": "threadcrest", "title": "Threadcrest", "version": __version__}}})
        initial = reply(0)
        if initial.get("error") is not None:
            raise OSError("Codex app-server initialization failed.")
        send({"method": "initialized"})
        out = []
        n = 0
        for method, params in calls:
            n += 1
            send({"id": n, "method": method, **({"params": params} if params is not None else {})})
            response = reply(n)
            # Older app servers accept a unit request; newer ones may require a parameter object.
            # Retry only a schema rejection, never an authorization, quota or provider failure.
            error = _object(response.get("error"))
            message = str(error.get("message") or "").lower()
            if (method == "account/rateLimits/read" and params is None and error.get("code") in (-32600, -32602)
                    and not _object(error.get("data")).get("reason")
                    and any(word in message for word in ("missing field", "missing params", "expected struct", "invalid params"))):
                n += 1
                send({"id": n, "method": method, "params": {}})
                response = reply(n)
            out.append(response)
        return out
    except (OSError, ValueError):
        if expired.is_set():
            raise TimeoutError("Codex quota request timed out.") from None
        raise
    finally:
        timer.cancel()
        osutil.kill_tree(proc)
        with contextlib.suppress(OSError, subprocess.TimeoutExpired):
            proc.wait(timeout=5)
        for pipe in (proc.stdin, proc.stdout):
            if pipe is not None:
                with contextlib.suppress(OSError):
                    pipe.close()


def _object(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def _rpc_failure(base: dict[str, Any], error: Any) -> dict[str, Any]:
    """Return a bounded, known diagnostic, never a provider body that could contain account information."""
    obj = _object(error)
    message = str(obj.get("message") or "").lower()
    code = obj.get("code")
    reason = _object(obj.get("data")).get("reason")
    if code == -32601:
        return {**base, "state": "error", "detail": "This Codex CLI does not support quota reads. Update Codex.",
                "diagnostic": "method_unavailable"}
    if reason == "usageUnavailable":
        return {**base, "state": "error", "detail": "Codex could not read ChatGPT usage for its selected provider.",
                "diagnostic": "provider_unavailable"}
    if any(word in message for word in ("401", "unauthorized", "not logged in", "not signed in",
                                        "authentication required", "auth token", "authentication failed")):
        return {**base, "state": "signed_out", "login": CODEX_LOGIN,
                "detail": "Sign in to Codex CLI with the same ChatGPT account.", "diagnostic": "login_required"}
    if "403" in message or "forbidden" in message:
        detail, kind = "Codex quota access was refused (403). Check account access and your connection.", "forbidden"
    elif "429" in message or "too many requests" in message:
        detail, kind = "The quota service is rate limiting reads. Try again shortly.", "rate_limited"
    elif any(word in message for word in ("timeout", "timed out", "connection", "network", "dns", "tls")):
        detail, kind = "Codex could not reach the quota service. Check your connection or VPN.", "network"
    elif code in (-32600, -32602):
        detail, kind = "Codex rejected the quota request. Check your Codex version and configuration.", "invalid_request"
    else:
        detail, kind = "Codex could not report quota. Check Codex login status and try again.", "rpc_error"
    return {**base, "state": "error", "detail": detail, "diagnostic": kind}


def _active_chatgpt(account: str | None = None) -> dict[str, Any]:
    try:
        return (auth.Store(account=account) if account is not None else auth.Store()).active() or {}
    except (OSError, ValueError):
        return {}


def _email(account: dict[str, Any]) -> str:
    value = account.get("email")
    return value.strip().casefold() if isinstance(value, str) else ""


def _codex_windows(snapshot: dict[str, Any]) -> list[dict[str, Any]]:
    return limits_policy.windows(snapshot)


def chatgpt(account_id: str | None = None) -> dict[str, Any]:
    """The ChatGPT plan's limits as the Codex CLI reports them."""
    # "service" is the name ui.service_text gives a session on this plan: how the page pairs the two
    base = {"source": "Codex CLI", "manage": auth.USAGE_URL, "service": "ChatGPT plan"}
    codex = find_codex()
    if not codex:
        return {**base, "state": "missing", "install": CODEX_INSTALL, "login": CODEX_LOGIN,
                "can_install": find_npm() is not None}
    try:
        # This is specifically the first-party ChatGPT plan, not the user's configured gateway/provider.
        # A neutral cwd avoids project config; -c is a per-process override, never a settings edit.
        identity, limits = _rpc([codex, "-c", 'model_provider="openai"', "app-server"],
                                [("account/read", {"refreshToken": True}), ("account/rateLimits/read", None)],
                                CODEX_TIMEOUT_S)
    except TimeoutError:
        return {**base, "state": "error", "detail": "Codex quota request timed out. Check your connection and retry.",
                "diagnostic": "timeout"}
    except (OSError, ValueError, UnicodeError):
        return {**base, "state": "error", "detail": "Could not start or communicate with Codex app-server.",
                "diagnostic": "app_server"}
    if "error" in identity:
        return _rpc_failure(base, identity["error"])
    if "error" in limits:
        return _rpc_failure(base, limits["error"])
    # The CLI can be signed in separately from Freehand. Expose only whether the emails agree,
    # never the account response, email or tokens. Email agreement does not prove a workspace/bucket matches.
    account = _object(identity.get("result")).get("account")
    if isinstance(account, dict) and account.get("type") in ("apiKey", "gateway", "gcp"):
        return {**base, "state": "signed_out", "login": CODEX_LOGIN,
                "detail": "Codex is not signed in with a ChatGPT subscription.", "diagnostic": "plan_login_required"}
    cli_email = _email(account) if isinstance(account, dict) else ""
    current_email = _email(_active_chatgpt(account_id) if account_id is not None else _active_chatgpt())
    match = limits_policy.account_match(current_email, cli_email, account_id is not None)
    if match == "different":
        return {**base, "state": "account_mismatch",
                "detail": "Codex CLI uses a different email from Freehand. Sign in to the same account."}
    if match == "unverified":
        return {**base, "state": "account_mismatch",
                "detail": "Codex CLI could not verify that it is signed in to this selected ChatGPT account."}
    result = _object(limits.get("result"))
    primary = _object(_object(result.get("rateLimitsByLimitId")).get("codex"))
    legacy = _object(result.get("rateLimits"))
    # Never substitute a model-specific or gateway bucket for the ordinary Codex subscription.
    snapshot = primary
    windows = _codex_windows(snapshot)
    if not windows and legacy.get("limitId") in (None, "", "codex"):
        snapshot = legacy
        windows = _codex_windows(snapshot)
    if not windows:
        return {**base, "state": "error", "detail": "Codex returned no usable 5h or weekly plan limits.",
                "diagnostic": "no_windows"}

    return {**base, "state": "ok", "plan": str(snapshot.get("planType") or ""),
            "account_match": match, "windows": windows}


READERS: dict[str, Callable[[], dict[str, Any]]] = {"chatgpt": chatgpt}


INSTALLERS: dict[str, Callable[[], dict[str, Any]]] = {"chatgpt": install_codex}


def install(service: str) -> dict[str, Any]:
    """Install the program that reports *service*'s limits, then forget what was read before it was there."""
    installer = INSTALLERS.get(service)
    if installer is None:
        return {"ok": False, "detail": "Nothing to install for this service."}
    result = installer()
    with _lock:
        for key in list(_cache):
            if key[0] == service:
                del _cache[key]
    return result


def read(service: str, fresh: bool = False, *, account_id: str | None = None) -> dict[str, Any] | None:
    """The limits of one service, or None when nothing can report them. Cached for a minute unless *fresh*."""
    reader = READERS.get(service)
    if reader is None:
        return None
    # If the Freehand login changes, cached limits of the previous account must not be reused.
    # No identity is sent to the page. Serialize refreshes to prevent multiple app-server launches.
    def key() -> tuple[str, str]:
        account = (_active_chatgpt(account_id) if account_id is not None else _active_chatgpt()) if service == "chatgpt" else {}
        identity = str(account.get("subject") or "") + ":" + _email(account)
        return service, ("bound:" + account_id + ":" + identity if account_id is not None else "default:" + identity)

    with _lock:
        identity = key()
        now = time.time()
        hit = _cache.get(identity)
        if hit and now - hit[0] < CACHE_S and not fresh:
            return hit[1]
        value = {**(chatgpt(account_id) if service == "chatgpt" and account_id is not None else reader()), "checked": time.time()}
        if identity != key():
            return {"state": "error", "service": value.get("service"), "source": value.get("source"),
                    "detail": "The active account changed while loading limits. Check again."}
        for old, cached in list(_cache.items()):
            if now - cached[0] >= CACHE_S or (old[0] == service and old[1].startswith("default:")
                                               and identity[1].startswith("default:")):
                del _cache[old]
        _cache[identity] = (now, value)
        return value
