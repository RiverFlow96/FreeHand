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
    blocked: "Blocked", needs_feedback: "Needs feedback",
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
  // Each window/pane owns its own native right drawer and session-local board.
  const taskToggle = document.getElementById("tasks-toggle");
  const toggleCount = document.getElementById("tasks-toggle-count");
  const board = document.getElementById("task-board");
  const taskList = document.getElementById("task-list");
  const taskCount = document.getElementById("task-count");
  const taskProgress = document.getElementById("task-progress");
  const taskSummary = document.getElementById("task-summary");
  const partners = document.getElementById("task-partners");
  const taskStates = {pending: "Pending", in_progress: "In progress", completed: "Completed", blocked: "Blocked"};
  let taskSignature = "";
  if (taskToggle) taskToggle.prepend(icon("checklist"));

  function syncDrawer() {
    taskToggle?.setAttribute("aria-expanded", String(view.drawer === "session-tasks"));
  }

  function clearTasks(message) {
    if (!board || !taskList || !taskCount || !taskProgress || !taskSummary) return;
    taskCount.textContent = "—";
    taskProgress.max = 1;
    taskProgress.value = 0;
    taskSummary.replaceChildren();
    if (partners) partners.replaceChildren();
    taskList.replaceChildren(el("li", "task-board-empty", message));
    if (toggleCount) toggleCount.textContent = "Tasks";
    taskSignature = "";
  }

  function openTasks() {
    if (!view.session || !board) return;
    sync();
    board.hidden = false;
    openDrawer("session-tasks", "Session tasks", [], [board]);
    syncDrawer();
  }
  if (taskToggle) {
    taskToggle.addEventListener("click", () => {
      if (view.drawer === "session-tasks") closeDrawer();
      else openTasks();
    });
  }
  window.freehandTasks = {open: openTasks, syncDrawer};

  function shownState(child) {
    const state = Object.hasOwn(states, child.status) ? child.status : "unknown";
    return state === "running" && ["blocked", "needs_feedback"].includes(child.progress?.state)
      ? child.progress.state : state;
  }

  // Historical agents retain their session and task links. A resumed worker automatically moves back to active.
  const isHistorical = child => ["completed", "idle", "interrupted", "failed"].includes(shownState(child));
  function historySection(items, renderItem, open, listed = false) {
    const group = el("details", "agent-history");
    group.open = open;
    const summary = el("summary", "agent-history-summary", `Agent history (${items.length})`);
    const failures = items.filter(item => ["failed", "interrupted"].includes(shownState(item))).length;
    if (failures) summary.append(el("span", "agent-history-warning", `${failures} need review`));
    const content = el(listed ? "ul" : "div", "agent-history-content");
    content.append(...items.map(renderItem));
    group.append(summary, content);
    if (!listed) return group;
    const wrapper = el("li", "agent-history-wrap");
    wrapper.append(group);
    return wrapper;
  }

  function renderPartners(children) {
    if (!partners) return;
    const cardFor = child => {
      const progress = child.progress;
      const state = Object.hasOwn(states, child.status) ? child.status : "unknown";
      const reporting = progress && ["blocked", "needs_feedback"].includes(progress.state);
      // The live lease remains the source of truth. An explicit report may precede the worker's exit.
      const shown = shownState(child);
      const card = el("div", "task-partner");
      const open = el("button", "task-partner-open");
      open.type = "button";
      open.title = `Open ${child.title || "agent"}`;
      open.dataset.agentId = child.id;
      open.onclick = () => go(child.id, child.title);
      const glyph = el("span", "agent-glyph");
      glyph.append(icon("branch"));
      const identity = el("span", "agent-body");
      identity.append(el("span", "agent-title", child.launch_model || "Agent"),
        el("span", "agent-meta", child.launch_effort || "Delegated worker"));
      const badge = el("span", "agent-status", states[shown]);
      badge.dataset.status = shown;
      open.append(glyph, identity, badge);
      card.append(open);
      if (typeof progress?.detail === "string" && progress.detail)
        card.append(el("p", "task-partner-detail", progress.detail));
      else if (child.title) card.append(el("p", "task-partner-detail", child.title));
      if (Number.isFinite(child.last_activity) && child.last_activity > 0) {
        const age = Math.max(0, Math.floor(Date.now() / 1000 - child.last_activity));
        const text = age < 20 ? "Activity just now" : age < 60 ? "Activity < 1 min ago" :
          `Activity ${Math.floor(age / 60)} min ago`;
        const note = el("p", "task-partner-age", text);
        note.title = new Date(child.last_activity * 1000).toLocaleString();
        card.append(note);
        if (state === "running" && age > 180 && !reporting) {
          card.append(el("p", "task-partner-age", "No recent recorded activity · still running"));
        }
      }
      if (state === "running" && reporting)
        card.append(el("p", "task-partner-age", "Yielding control after the current tool batch"));
      return card;
    };
    const focused = partners.contains(document.activeElement) ? document.activeElement.dataset.agentId : null;
    const historyOpen = Boolean(partners.querySelector(".agent-history")?.open);
    const active = children.filter(child => !isHistorical(child));
    const history = children.filter(isHistorical);
    const cards = active.map(cardFor);
    if (!active.length) cards.push(el("div", "task-board-empty", history.length
      ? "No active delegated agents." : "No delegated agent in this session."));
    if (history.length) cards.push(historySection(history, cardFor, historyOpen));
    partners.replaceChildren(...cards);
    if (focused) partners.querySelectorAll("button").forEach(button => {
      if (button.dataset.agentId === focused) button.focus();
    });
  }

  function renderTasks(result, children) {
    if (!board || !taskList || !taskCount || !taskProgress || !taskSummary || !taskToggle || !toggleCount) return;
    if (!Object.hasOwn(result, "tasks")) {
      taskToggle.hidden = true;
      clearTasks("Task tracking is unavailable on this service.");
      return;
    }
    taskToggle.hidden = false;
    board.hidden = false;
    const tasks = Array.isArray(result.tasks) ? result.tasks.filter(t =>
      validId(t.id) && Object.hasOwn(taskStates, t.status) && typeof t.title === "string") : [];
    const counts = {completed: 0, in_progress: 0, pending: 0, blocked: 0};
    for (const task of tasks) counts[task.status]++;
    const known = Array.isArray(result.tasks);
    taskCount.textContent = known ? `${counts.completed}/${tasks.length}` : "Unavailable";
    toggleCount.textContent = known && tasks.length ? `Tasks ${taskCount.textContent}` : "Tasks";
    taskToggle.title = known ? `Session tasks · ${counts.completed} of ${tasks.length} complete` : "Task data unavailable";
    taskToggle.setAttribute("aria-label", taskToggle.title);
    taskToggle.classList.toggle("tasks-active", counts.in_progress > 0);
    taskProgress.max = Math.max(1, tasks.length);
    taskProgress.value = counts.completed;
    renderPartners(children);
    const next = JSON.stringify([result.tasks, children.map(c => [c.id, c.task_id, shownState(c), c.title])]);
    if (next === taskSignature) return;
    taskSignature = next;
    taskSummary.replaceChildren(...(known ? Object.entries(counts).map(([state, n]) => {
      const stat = el("div", "task-summary-item");
      stat.dataset.status = state;
      stat.append(el("strong", "", String(n)), el("span", "", taskStates[state]));
      return stat;
    }) : []));
    const focus = taskList.contains(document.activeElement) ? document.activeElement.dataset.agentId : null;
    const rows = tasks.map((task, index) => {
      const li = el("li", "task-board-row");
      li.dataset.status = task.status;
      const primary = el("div", "task-board-primary");
      const badge = el("span", "task-mark", task.status === "completed" ? "✓" :
        task.status === "in_progress" ? "◉" : task.status === "blocked" ? "!" : "○");
      badge.dataset.status = task.status;
      badge.setAttribute("aria-hidden", "true");
      const description = el("div", "task-board-description");
      const title = el("span", "task-board-title", task.title);
      title.title = task.title;
      description.append(title, el("span", "task-board-state", taskStates[task.status]));
      primary.append(badge, description, el("span", "task-position", String(index + 1).padStart(2, "0")));
      li.append(primary);
      for (const child of children.filter(c => c.task_id === task.id)) {
        const link = el("button", "task-board-agent", `${child.launch_model || "Agent"} · ${states[shownState(child)]}`);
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
      const state = shownState(item);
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
    const liveChildren = children.filter(child => !isHistorical(child));
    const history = children.filter(isHistorical);
    const label = total || result.truncated ? `Agents ${liveChildren.length}` : parent ? "Parent" : "Agents 0";
    count.textContent = label;
    toggle.classList.toggle("agents-active", active > 0);
    toggle.title = total || result.truncated ? `${liveChildren.length} active · ${total} total delegated agents` : parent ? "Open parent session" : "No tracked agents";
    toggle.setAttribute("aria-label", toggle.title);
    details.textContent = total || result.truncated ? `${active} running · ${history.length} in history${result.truncated ? " · limited list" : ""}` :
      parent ? "Delegated session" : "No tracked agents. Use the Threadcrest delegate command.";
    const next = JSON.stringify([parent, children]);
    if (signature === next) return;
    signature = next;
    const focused = list.contains(document.activeElement) ? document.activeElement.dataset : null;
    const historyOpen = Boolean(list.querySelector(".agent-history")?.open);
    const rows = [...(parent ? [row(parent, true)] : []), ...liveChildren.map(item => row(item))];
    if (history.length) rows.push(historySection(history, item => row(item), historyOpen, true));
    list.replaceChildren(...rows);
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
    const visible = !panel.hidden || view.drawer === "session-tasks";
    timer = setTimeout(() => refresh(id, revision), fast ? 2500 : visible ? 6000 : 20000);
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
      if (error.httpStatus === 404 || error.code === "stale") {
        unavailable = true; toggle.hidden = true; expand(false);
        if (taskToggle) taskToggle.hidden = true;
        clearTasks("Task tracking is unavailable on this service.");
      } else if (data && !toggle.hidden) {
        details.textContent = "Connection interrupted · last known status";
        if (taskCount) taskCount.textContent = "Last known";
      } else clearTasks("Could not load session tasks. Retrying…");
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
    if (taskToggle) {
      taskToggle.hidden = !sid;
      taskToggle.classList.toggle("tasks-active", false);
      taskToggle.title = "Session tasks";
      taskToggle.setAttribute("aria-label", "Session tasks");
    }
    clearTasks("Loading session tasks…");
    syncDrawer();
    expand(false);
    list.replaceChildren();
    if (sid) void refresh(sid, generation);
  }
  addEventListener("freehand-state", sync);
  addEventListener("pagehide", () => { generation++; clearTimeout(timer); });
  sync();
})();
