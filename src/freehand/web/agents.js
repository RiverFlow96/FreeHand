// Read-only observation of locally recorded agent relationships. Never start a model from this panel.
(() => {
  "use strict";
  const toggle = document.getElementById("agents-toggle");
  const panel = document.getElementById("agents-panel");
  const count = document.getElementById("agents-count");
  const list = document.getElementById("agents-list");
  const details = document.getElementById("agents-detail");
  if (!toggle || !panel || !count || !list || !details) return;

  toggle.prepend(icon("branch"));
  const states = {
    running: "Running", completed: "Completed", idle: "Idle", failed: "Failed",
    interrupted: "Interrupted", starting: "Not started", unknown: "Unknown",
  };
  const validId = id => typeof id === "string" && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,127}$/.test(id);
  const el = (tag, cls, text) => {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  let sid = null, generation = 0, timer = 0, signature = "", data = null, unavailable = false;
  let inflight = false, busySeen = false;
  const board = document.getElementById(splitSession ? "pane-task-board" : "task-board");
  const taskList = document.getElementById(splitSession ? "pane-task-list" : "task-list");
  const taskCount = document.getElementById(splitSession ? "pane-task-count" : "task-count");
  const taskStates = {pending: "Pending", in_progress: "In progress", completed: "Completed", blocked: "Blocked"};
  let taskSignature = "";

  function renderTasks(result, children) {
    if (!board || !taskList || !taskCount) return;
    if (!Object.hasOwn(result, "tasks")) { board.hidden = true; return; }
    board.hidden = false;
    const tasks = Array.isArray(result.tasks) ? result.tasks.filter(t =>
      validId(t.id) && Object.hasOwn(taskStates, t.status) && typeof t.title === "string") : [];
    taskCount.textContent = result.tasks === null ? "Unavailable" :
      tasks.length ? `${tasks.filter(t => t.status === "completed").length}/${tasks.length}` : "0";
    const next = JSON.stringify([result.tasks, children.map(c => [c.id, c.task_id, c.status, c.title])]);
    if (next === taskSignature) return;
    taskSignature = next;
    const focus = taskList.contains(document.activeElement) ? document.activeElement.dataset.agentId : null;
    const rows = tasks.map(task => {
      const li = el("li", "task-board-row");
      const primary = el("div", "task-board-primary");
      const badge = el("span", "task-mark", task.status === "completed" ? "✓" :
        task.status === "in_progress" ? "◉" : task.status === "blocked" ? "!" : "○");
      badge.dataset.status = task.status;
      badge.setAttribute("aria-label", taskStates[task.status]);
      badge.title = taskStates[task.status];
      const title = el("span", "task-board-title", task.title);
      title.title = task.title;
      primary.append(badge, title);
      li.append(primary, el("span", "task-board-state", taskStates[task.status]));
      for (const child of children.filter(c => c.task_id === task.id)) {
        const link = el("button", "task-board-agent", `${child.launch_model || "Agent"} · ${states[child.status] || "Unknown"}`);
        link.type = "button";
        link.dataset.agentId = child.id;
        link.title = `Open ${child.title || "agent"}`;
        link.onclick = () => go(child.id, child.title);
        li.append(link);
      }
      return li;
    });
    if (!rows.length) rows.push(el("li", "task-board-empty",
      result.tasks === null ? "Task data could not be read." : "No tasks recorded for this session."));
    taskList.replaceChildren(...rows);
    if (focus) taskList.querySelectorAll("button").forEach(button => {
      if (button.dataset.agentId === focus) button.focus();
    });
  }

  function expand(open) {
    panel.hidden = !open;
    toggle.setAttribute("aria-expanded", String(open));
  }
  toggle.addEventListener("click", () => expand(panel.hidden));
  panel.addEventListener("keydown", event => {
    if (event.key === "Escape") { expand(false); toggle.focus(); event.stopPropagation(); }
  });

  function go(id, title, split = false) {
    if (!validId(id)) return;
    if (splitSession) {
      // This iframe cannot navigate to a different session; use the shared pane manager.
      window.parent.freehandSplit?.openRelated(id, title);
    } else if (split) {
      window.freehandSplit?.open(id, title);
    } else {
      void guard(openSession)(id);
    }
  }

  function row(item, parent = false) {
    const title = item.title || (parent ? "Parent session" : "Untitled agent");
    const container = el("li", "agent-row");
    const open = el("button", "agent-open");
    open.type = "button";
    open.dataset.agentId = item.id;
    open.title = title;
    open.setAttribute("aria-label", parent ? "Open parent session: " + title : "Open agent: " + title);
    const glyph = el("span", "agent-glyph");
    glyph.append(icon(parent ? "rewind" : "branch"));
    const body = el("span", "agent-body");
    body.append(el("span", "agent-title", title));
    const info = parent ? "Parent session" : [item.launch_model || "Model unavailable", item.launch_effort]
      .filter(Boolean).join(" · ");
    const meta = el("span", "agent-meta", info);
    meta.title = parent ? title : "Model and effort when this agent was launched";
    body.append(meta);
    open.append(glyph, body);
    if (!parent) {
      const state = Object.hasOwn(states, item.status) ? item.status : "unknown";
      const status = el("span", "agent-status", states[state]);
      status.dataset.status = state;
      open.append(status);
    }
    open.onclick = () => go(item.id, title);
    container.append(open);
    if (!splitSession) {
      const beside = el("button", "agent-beside icon");
      beside.type = "button";
      beside.dataset.agentId = item.id;
      beside.dataset.agentSplit = "1";
      beside.title = "Open beside";
      beside.setAttribute("aria-label", "Open beside: " + title);
      beside.append(icon("columns"));
      beside.onclick = () => go(item.id, title, true);
      container.append(beside);
    }
    return container;
  }

  function render(result) {
    data = result;
    const children = Array.isArray(result.children) ? result.children.filter(item => validId(item.id)) : [];
    const parent = result.parent && validId(result.parent.id) ? result.parent : null;
    const total = Number.isSafeInteger(result.total) ? result.total : children.length;
    const active = Number.isSafeInteger(result.running) ? result.running : 0;
    renderTasks(result, children);
    toggle.hidden = false;
    const label = total || result.truncated ? `Agents ${total}${result.truncated ? "+" : ""}` : parent ? "Parent" : "Agents 0";
    count.textContent = label;
    toggle.classList.toggle("agents-active", active > 0);
    toggle.title = total || result.truncated ? `${total} delegated agents found · ${active} running` : parent ? "Open parent session" : "No tracked agents";
    toggle.setAttribute("aria-label", toggle.title);
    details.textContent = total || result.truncated ? `${active} running · ${total} ${result.truncated ? "found · limited list" : "total"}` :
      parent ? "Delegated session" : "No tracked agents. Use the Threadcrest delegate command.";
    const next = JSON.stringify([parent, children]);
    if (signature === next) return;
    signature = next;
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset : null;
    list.replaceChildren(...[...(parent ? [row(parent, true)] : []), ...children.map(item => row(item))]);
    if (focused?.agentId) {
      const target = [...list.querySelectorAll("button")].find(button =>
        button.dataset.agentId === focused.agentId && button.dataset.agentSplit === focused.agentSplit);
      (target || toggle).focus();
    }
  }

  function schedule(id, revision) {
    if (revision !== generation || !id || unavailable) return;
    clearTimeout(timer);
    const fast = atWork(view.state) || data?.running > 0;
    timer = setTimeout(() => refresh(id, revision), fast ? 2500 : panel.hidden ? 20000 : 6000);
  }

  async function refresh(id, revision) {
    if (inflight || unavailable || revision !== generation) return;
    inflight = true;
    try {
      const response = await api(`/api/sessions/${encodeURIComponent(id)}/agents`);
      if (revision !== generation || view.session !== id) return;
      render(response);
    } catch (error) {
      if (revision !== generation || view.session !== id) return;
      // A previous runtime (including the Rust preview) need not implement the endpoint.
      if (error.httpStatus === 404 || error.code === "stale") { unavailable = true; toggle.hidden = true; if (board) board.hidden = true; expand(false); }
      else if (data && !toggle.hidden) {
        details.textContent = "Connection interrupted · last known status";
        if (taskCount) taskCount.textContent = "Last known";
      }
    } finally {
      if (revision === generation) { inflight = false; schedule(id, revision); }
    }
  }

  function sync() {
    const next = view.session || null;
    const busy = Boolean(atWork(view.state));
    if (next === sid) {
      if (busy && !busySeen && sid && !inflight && !unavailable) {
        clearTimeout(timer);
        void refresh(sid, generation);
      }
      busySeen = busy;
      return;
    }
    sid = next;
    generation++;
    unavailable = false;
    inflight = false;
    busySeen = busy;
    clearTimeout(timer);
    data = null;
    signature = "";
    toggle.hidden = true;
    if (board) board.hidden = true;
    if (taskList) taskList.replaceChildren();
    taskSignature = "";
    expand(false);
    list.replaceChildren();
    if (sid) void refresh(sid, generation);
  }
  addEventListener("freehand-state", sync);
  addEventListener("pagehide", () => { generation++; clearTimeout(timer); });
  sync();
})();
