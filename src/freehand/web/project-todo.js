// The backlog is project-owned Markdown. Selecting checkboxes prepares an unsent draft, not an agent turn.
(() => {
  "use strict";
  const button = $("project-todo");
  if (!button || splitSession) return;
  button.prepend(icon("checklist"));
  const limit = 30;
  const currentProject = () => view.state?.project || view.cwd || null;

  async function open(folder = currentProject()) {
    if (!folder) {
      const {rows} = await api(withCwd("/api/sidebar?kind=projects&pages=10"));
      const choices = (rows || []).filter(p => p.path && !p.missing && p.available !== false)
        .map(p => ({value: p.path, label: p.name || baseName(p.path), detail: p.path}));
      if (!choices.length) { toast("Add a project with TODO.md first."); return; }
      folder = await choose("Project TODO", "Choose the project whose checklist you want to open.", choices);
      if (!folder) return;
    }
    const body = el("section", "workbench project-todo-board");
    const stillHere = () => body.isConnected && view.drawer === "project-todo" && !$("drawer").hidden;
    const refresh = el("button", "icon");
    refresh.type = "button";
    refresh.title = "Refresh TODO.md";
    refresh.setAttribute("aria-label", refresh.title);
    refresh.append(icon("refresh"));
    refresh.onclick = () => void guard(open)(folder);
    openDrawer("project-todo", "Project TODO", [refresh], [body]);
    body.append(el("p", "lede", "Reading TODO.md…"));
    let data;
    try {
      data = await api("/api/workbench/project-todo?" + new URLSearchParams({folder}));
    } catch (error) {
      if (stillHere()) body.replaceChildren(el("p", "wb-error", error.message));
      return;
    }
    if (!stillHere()) return;
    if (!data.exists) {
      body.replaceChildren(panelEmpty("checklist", "No TODO.md found",
        "Create TODO.md in the project root with Markdown checkboxes, then refresh."));
      return;
    }
    const tasks = Array.isArray(data.tasks) ? data.tasks : [];
    const chosen = new Set();
    let preparing = false;
    const pending = tasks.filter(task => !task.completed).length;
    const title = el("div", "project-todo-heading");
    const projectName = el("h3", "", baseName(folder));
    projectName.title = folder;
    title.append(projectName, el("span", "project-todo-source", "TODO.md"));
    const count = el("p", "lede", `${pending} pending · ${tasks.length - pending} completed`);
    const options = el("div", "project-todo-options");
    const search = el("input", "project-todo-search");
    search.type = "search";
    search.placeholder = "Filter tasks";
    search.setAttribute("aria-label", search.placeholder);
    const show = el("label", "project-todo-show");
    const complete = el("input");
    complete.type = "checkbox";
    show.append(complete, " Show completed");
    options.append(search, show);
    const rows = el("div", "project-todo-rows");
    const footer = el("div", "project-todo-footer");
    const selected = el("span", "project-todo-selected", "0 selected");
    selected.setAttribute("role", "status");
    const clear = el("button", "quiet-btn", "Clear");
    clear.type = "button";
    const start = el("button", "btn ink", "Prepare session");
    start.type = "button";
    start.disabled = true;
    footer.append(selected, clear, start);
    const explanation = el("p", "project-todo-note",
      "Creates a new conversation with an editable prompt. Nothing is sent automatically.");
    function updateSelection() {
      selected.textContent = `${chosen.size} selected`;
      clear.disabled = preparing || !chosen.size;
      start.disabled = preparing || !chosen.size;
      start.textContent = preparing ? "Preparing…" : "Prepare session";
      for (const checkbox of rows.querySelectorAll("input[data-line]")) {
        const line = Number(checkbox.dataset.line);
        checkbox.disabled = preparing || checkbox.dataset.completed === "1"
          || (!chosen.has(line) && chosen.size >= limit);
      }
    }
    function render() {
      const query = search.value.trim().toLowerCase();
      rows.replaceChildren();
      let group = null;
      for (const task of tasks) {
        if (task.completed && !complete.checked) continue;
        const section = (task.section || []).join(" / ");
        const context = (task.parents || []).join(" / ");
        if (query && ![section, context, task.title].join(" ").toLowerCase().includes(query)) continue;
        if (section !== group) {
          group = section;
          rows.append(el("h4", "project-todo-section", section || "Tasks"));
        }
        const row = el("label", "project-todo-row");
        row.dataset.completed = task.completed ? "1" : "0";
        const checkbox = el("input");
        checkbox.type = "checkbox";
        checkbox.dataset.line = String(task.line);
        checkbox.dataset.completed = row.dataset.completed;
        checkbox.checked = task.completed || chosen.has(task.line);
        const info = el("span", "project-todo-info");
        info.append(el("span", "project-todo-title", task.title), el("span", "project-todo-line",
          (context ? context + " · " : "") + "Line " + task.line));
        checkbox.onchange = () => {
          if (checkbox.checked && chosen.size < limit) chosen.add(task.line);
          else chosen.delete(task.line);
          checkbox.checked = task.completed || chosen.has(task.line);
          row.classList.toggle("selected", chosen.has(task.line));
          updateSelection();
        };
        row.classList.toggle("selected", chosen.has(task.line));
        row.append(checkbox, info);
        rows.append(row);
      }
      if (!rows.childElementCount) rows.append(el("p", "lede", query ? "No matching tasks." : "No pending tasks."));
      updateSelection();
    }
    search.oninput = render;
    complete.onchange = render;
    clear.onclick = () => { chosen.clear(); render(); };
    start.onclick = guard(async () => {
      if (preparing || !chosen.size) return;
      preparing = true;
      updateSelection();
      try {
        const draft = await api("/api/workbench/project-todo", {folder, revision: data.revision, lines: [...chosen]});
        if (stillHere()) await startProjectTodoDraft(folder, draft.prompt, draft.title, stillHere);
      } finally {
        preparing = false;
        if (stillHere()) updateSelection();
      }
    });
    body.replaceChildren(title, count, options, rows, footer, explanation);
    render();
  }
  button.addEventListener("click", guard(() => open()));
  window.freehandProjectTodo = {open: guard(open)};
})();
