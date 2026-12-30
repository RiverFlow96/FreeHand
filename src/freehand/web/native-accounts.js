"use strict";
(() => {
  // This short-lived local ticket is not a provider token. Keep it per tab,
  // per origin and out of the address after the initial navigation.
  const params = new URLSearchParams(location.search);
  const given = params.get("token");
  const key = "freehandAccountManagerTicket";
  let token = given || "";
  try {
    if (given) sessionStorage.setItem(key, given);
    else token = sessionStorage.getItem(key) || "";
  } catch { /* in-memory ticket is enough */ }
  if (given) {
    params.delete("token");
    history.replaceState(null, "", location.pathname + (params.size ? "?" + params : ""));
  }
  const $ = id => document.getElementById(id);
  const add = $("add-account"), refresh = $("refresh"), list = $("account-list"), status = $("account-status");
  const cancel = $("cancel-login"), mode = $("mode"), dialog = $("logout-dialog");
  let current = null, waiting = false, timer = null, pendingLogout = null, lastRows = "";
  function control(label, action, danger = false) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "account-button" + (danger ? " account-danger" : "");
    button.textContent = label;
    button.addEventListener("click", action);
    return button;
  }
  function text(tag, cls, value) {
    const n = document.createElement(tag);
    n.className = cls;
    n.textContent = value;
    return n;
  }
  async function api(path, body) {
    if (!token) throw new Error("Open the account manager from the Freehand launch address.");
    const headers = {Authorization: "Bearer " + token};
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const response = await fetch(path, {method: body === undefined ? "GET" : "POST",
      headers, body: body === undefined ? undefined : JSON.stringify(body), cache: "no-store", credentials: "omit"});
    const result = await response.json();
    if (!response.ok) throw new Error(result.error || "Account operation unavailable.");
    return result;
  }
  function note(message, state = "") {
    if (status.textContent !== message) status.textContent = message;
    status.parentElement.dataset.state = state;
  }
  function describe(op) {
    if (!op || op.status === "idle") return "No account operation is running.";
    if (op.status === "starting") return "Starting account operation…";
    if (op.status === "awaiting_browser") return "Finish signing in using your system browser.";
    if (op.status === "cancelling") return "Cancelling sign-in…";
    if (op.status === "cancelled") return op.outcome?.message || "Sign-in cancelled.";
    if (op.status === "failed") return op.outcome?.message || "Account operation failed.";
    if (op.status === "done") {
      if (op.action === "logout") return op.outcome?.revoked
        ? "Signed out. Revocation confirmed." : "Local tokens cleared. Remote revocation not confirmed.";
      if (op.action === "select") return "Selected account will apply to your next launch.";
      return op.outcome?.ready ? "Account signed in successfully." : "Account saved, but plan access is unavailable.";
    }
    return "Checking account operation…";
  }
  function paint(data) {
    current = data;
    const op = data.operation;
    const busy = Boolean(op?.busy || waiting);
    mode.hidden = data.mode !== "synthetic";
    mode.textContent = data.mode === "synthetic" ? "SYNTHETIC TEST" : "";
    const rows = JSON.stringify([data.active, data.accounts]);
    if (rows !== lastRows) {
      lastRows = rows;
      list.replaceChildren();
      if (!data.accounts.length) list.append(text("p", "account-empty", "No accounts saved. Continue with ChatGPT to add one."));
      for (const account of data.accounts) {
        const row = text("article", "account-row", "");
        const left = text("div", "account-identity", "");
        left.append(text("div", "account-name", account.email || account.id));
        const meta = text("div", "account-meta", "");
        meta.append(text("span", "", account.ready ? "Plan ready" : account.signed_in ? "Plan unavailable" : "Sign-in needed"));
        if (account.id === data.active) meta.append(text("span", "account-selected", "Selected"));
        left.append(meta);
        const actions = text("div", "account-actions", "");
        const use = control(account.id === data.active ? "Selected" : "Use account", () => action({action:"select",subject:account.id}));
        use.dataset.inactive = String(account.id === data.active);
        actions.append(use);
        if (account.registered) actions.append(control("Sign in again", () => action({action:"reauth",subject:account.id})));
        if (account.signed_in) actions.append(control("Sign out", () => {
          pendingLogout = account.id;
          $("logout-account").textContent = account.email || account.id;
          dialog.showModal();
          $("logout-back").focus();
        }, true));
        row.append(left, actions);
        list.append(row);
      }
    }
    list.setAttribute("aria-busy", String(busy));
    for (const node of list.querySelectorAll("button")) node.disabled = busy || node.dataset.inactive === "true";
    add.disabled = busy;
    refresh.disabled = waiting;
    cancel.hidden = !op?.cancellable;
    cancel.disabled = waiting;
    note(describe(op), op?.status);
    clearTimeout(timer);
    if (op?.busy) timer = setTimeout(load, 650);
  }
  function failure(err) {
    note(err.message || "Account manager unavailable.", "failed");
    list.setAttribute("aria-busy", "false");
    add.disabled = true;
    refresh.disabled = false;
    for (const button of list.querySelectorAll("button")) button.disabled = true;
    // If a response was lost, do not retry a mutation. Poll only.
    clearTimeout(timer);
    if (current?.operation?.busy) timer = setTimeout(load, 1000);
  }
  async function load() {
    if (waiting) return;
    waiting = true;
    try {
      const data = await api("/api/accounts");
      waiting = false;
      paint(data);
    } catch (err) { waiting = false; failure(err); }
  }
  async function action(body) {
    if (waiting || (current?.operation?.busy && body.action !== "cancel")) return;
    waiting = true;
    if (current) paint(current);
    note("Requesting account operation…");
    try {
      await api("/api/accounts/action", body);
      waiting = false;
      await load();
    } catch (err) { waiting = false; failure(err); }
  }
  add.addEventListener("click", () => action({action:"login"}));
  refresh.addEventListener("click", load);
  cancel.addEventListener("click", () => action({action:"cancel",id:current?.operation?.id}));
  $("logout-back").addEventListener("click", () => {pendingLogout = null; dialog.close();});
  $("logout-confirm").addEventListener("click", () => {
    const subject = pendingLogout;
    pendingLogout = null; dialog.close();
    if (subject) action({action:"logout",subject,confirm:true});
  });
  dialog.addEventListener("cancel", () => {pendingLogout = null;});
  void load();
})();
