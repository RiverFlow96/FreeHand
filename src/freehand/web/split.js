// A split is a layout of existing sessions, not another agent or worktree.
// Each embedded page owns its original session controller, event stream and draft.
(() => {
  "use strict";
  if (location.pathname === "/pane" && window.parent !== window) return;
  const grid = document.getElementById("session-grid");
  if (!grid) return;
  const MAX = 4, active = new Map();
  let dragged = null, preview = null, closing = false;
  const main = grid.querySelector("main");
  const primary = document.createElement("div");
  primary.className = "split-leaf split-primary";
  grid.append(primary);
  primary.append(main);
  const exit = document.getElementById("split-exit");
  // Never reparent an existing iframe: doing so reloads its document and can lose in-flight UI state.
  let tree = { leaf: primary };
  function replace(node, target, next) {
    if (node.leaf) return node.leaf === target ? next : node;
    return {...node, children: node.children.map(child => replace(child, target, next))};
  }
  function prune(node, leaf) {
    if (node.leaf) return node.leaf === leaf ? null : node;
    const children = node.children.map(child => prune(child, leaf)).filter(Boolean);
    return children.length === 1 ? children[0] : {...node, children};
  }
  function layout(node, x=0, y=0, w=100, h=100) {
    if (node.leaf) {
      Object.assign(node.leaf.style, {left: x+"%", top: y+"%", width: w+"%", height: h+"%"});
      return;
    }
    const horizontal = node.axis === "horizontal";
    node.children.forEach((child, i) => layout(child, x + (horizontal ? i*w/2 : 0),
      y + (horizontal ? 0 : i*h/2), horizontal ? w/2 : w, horizontal ? h : h/2));
  }
  const leaves = () => [...grid.querySelectorAll(".split-leaf")];
  const update = () => {
    const split = active.size > 0;
    grid.classList.toggle("has-splits", split);
    exit.hidden = !split;
    layout(tree);
  };
  function reset() {
    dragged = null;
    grid.classList.remove("split-dragging");
    if (preview) preview.removeAttribute("data-edge");
    preview = null;
  }
  function dropLayer(leaf) {
    const layer = document.createElement("div");
    layer.className = "split-drop";
    layer.setAttribute("aria-hidden", "true");
    leaf.append(layer);
    layer.addEventListener("dragover", event => {
      if (!dragged || active.size >= MAX - 1) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
      const r = layer.getBoundingClientRect();
      const x = Math.max(0, Math.min(1, (event.clientX - r.left) / r.width));
      const y = Math.max(0, Math.min(1, (event.clientY - r.top) / r.height));
      const edges = [["left", x], ["right", 1-x], ["top", y], ["bottom", 1-y]];
      edges.sort((a, b) => a[1] - b[1]);
      if (preview !== layer) { preview?.removeAttribute("data-edge"); preview = layer; }
      layer.dataset.edge = !view.session ? "full" : edges[0][0];
    });
    layer.addEventListener("dragleave", event => {
      if (!layer.contains(event.relatedTarget)) layer.removeAttribute("data-edge");
    });
    layer.addEventListener("drop", event => {
      if (!dragged || !layer.dataset.edge) { reset(); return; }
      event.preventDefault();
      event.stopPropagation();
      const session = dragged, edge = layer.dataset.edge;
      reset();
      open(session.id, session.title, leaf, edge);
    });
  }
  dropLayer(primary);
  function bindRow(row, id, title) {
    if (row.draggable) return;
    row.draggable = true;
    row.dataset.splitSession = id;
    row.addEventListener("dragstart", event => {
      if (event.target.closest("button") || id === view.session || active.has(id)) { event.preventDefault(); return; }
      if (active.size >= MAX - 1) { event.preventDefault(); toast("At most four sessions can be shown."); return; }
      dragged = { id, title };
      event.dataTransfer.setData("application/x-freehand-session", id);
      event.dataTransfer.effectAllowed = "copy";
      grid.classList.add("split-dragging");
    });
    row.addEventListener("dragend", reset);
  }
  document.addEventListener("dragend", reset);
  document.addEventListener("drop", reset);
  document.addEventListener("keydown", e => { if (e.key === "Escape") reset(); });
  function focusSession(id) {
    const node = active.get(id);
    if (!node) return false;
    node.frame.contentWindow?.focus();
    node.frame.focus();
    return true;
  }
  function open(id, title, target = primary, edge = "right") {
    if (!/^[A-Za-z0-9_.-]+$/.test(id) || id === view.session || focusSession(id)) return false;
    if (!view.session) { void guard(openSession)(id); return true; }
    if (closing || active.size >= MAX - 1) { toast("At most four sessions can be shown."); return false; }
    if (!leaves().includes(target) || !["left","right","top","bottom"].includes(edge)) return false;
    const leaf = document.createElement("div");
    leaf.className = "split-leaf split-secondary";
    const frame = document.createElement("iframe");
    frame.title = title || "Conversation";
    frame.src = "/pane#" + encodeURIComponent(id);
    const close = document.createElement("button");
    close.className = "split-close icon";
    close.type = "button";
    close.title = "Close pane";
    close.setAttribute("aria-label", "Close pane: " + (title || "Conversation"));
    close.textContent = "×";
    close.addEventListener("click", () => { void remove(id); });
    leaf.append(frame, close);
    dropLayer(leaf);
    const children = edge === "left" || edge === "top" ? [{leaf}, {leaf: target}] : [{leaf: target}, {leaf}];
    tree = replace(tree, target, {axis: ["left","right"].includes(edge) ? "horizontal" : "vertical", children});
    grid.append(leaf);
    active.set(id, { leaf, frame, close });
    update();
    return true;
  }
  async function remove(id) {
    const node = active.get(id);
    if (!node || node.close.disabled) return false;
    node.close.disabled = true;
    try {
      // Preserve draft text/attachments before unmounting, and don't cancel the agent's running turn.
      const page = node.frame.contentWindow;
      if (page && typeof page.keepDraft === "function") {
        page.keepDraft();
        page.saveDrafts();
        if (!await page.freehandStorage.flush()) { toast("Draft could not be saved. Keep this pane open and retry."); return false; }
      }
      tree = prune(tree, node.leaf);
      node.leaf.remove();
      active.delete(id);
      update();
      return true;
    } catch {
      toast("Could not close this pane safely. Try again.");
      return false;
    } finally { node.close.disabled = false; }
  }
  exit.addEventListener("click", async () => {
    if (closing) return;
    closing = true;
    try {
      // Flush the primary editor as well: its debounce may still be pending when the last pane is removed.
      keepDraft();
      saveDrafts();
      if (!await window.freehandStorage.flush()) {
        toast("Draft could not be saved. Keep the panes open and retry.");
        return;
      }
      for (const id of [...active.keys()]) if (!await remove(id)) break;
    } finally { closing = false; }
  });
  window.freehandSplit = { bindRow, open, focusSession };
  // Rows drawn while this script was loading are also draggable.
  document.querySelectorAll("[data-split-session]").forEach(row => bindRow(row, row.dataset.splitSession, row.title));
})();
