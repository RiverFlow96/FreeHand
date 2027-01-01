// A split is a layout of existing sessions, not another agent or worktree.
// Each embedded page owns its original session controller, event stream and draft.
(() => {
  "use strict";
  const closeButton = document.getElementById("split-close");
  if (closeButton) closeButton.append(icon("close"));
  if (splitSession) {
    closeButton.hidden = false;
    closeButton.addEventListener("click", () => { void window.parent.freehandSplit?.close(splitSession); });
    return;
  }
  const grid = document.getElementById("session-grid");
  if (!grid) return;
  const MAX = 4, active = new Map();
  let candidate = null, dragged = null, preview = null, closing = false, suppressClick = false;
  const main = grid.querySelector("main");
  const primary = document.createElement("div");
  primary.className = "split-leaf split-primary";
  grid.append(primary);
  primary.append(main);
  let promoting = null, resizing = null;
  const handles = new Map();
  // Never reparent an existing iframe: doing so reloads its document and can lose in-flight UI state.
  let tree = { leaf: primary };
  function replace(node, target, next) {
    if (node.leaf) return node.leaf === target ? next : node;
    node.children = node.children.map(child => replace(child, target, next));
    return node;
  }
  function prune(node, leaf) {
    if (node.leaf) return node.leaf === leaf ? null : node;
    node.children = node.children.map(child => prune(child, leaf)).filter(Boolean);
    return node.children.length === 1 ? node.children[0] : node;
  }
  function minimum(node, axis) {
    if (node.leaf) return axis === "horizontal" ? 300 : 210;
    const sizes = node.children.map(child => minimum(child, axis));
    return node.axis === axis ? sizes[0] + sizes[1] : Math.max(...sizes);
  }
  function bounds(node, extent) {
    const [a, b] = node.children.map(child => minimum(child, node.axis));
    // Smaller windows still tile proportionally rather than overflow or collapse a composer.
    const space = Math.max(extent, a + b);
    return [a / space, 1 - b / space];
  }
  function clamp(node, value, extent) {
    const [lo, hi] = bounds(node, extent);
    return Math.min(hi, Math.max(lo, value));
  }
  const horizontal = node => node.axis === "horizontal";
  function endResize(cancel = false) {
    if (!resizing) return;
    const {node, handle, pointer, original} = resizing;
    resizing = null;
    if (cancel) node.ratio = original;
    document.body.classList.remove("split-resizing", "split-resizing-row");
    if (handle.hasPointerCapture(pointer)) handle.releasePointerCapture(pointer);
    update();
  }
  function createHandle(node) {
    const handle = document.createElement("div");
    handle.className = "split-divider " + (horizontal(node) ? "split-divider-col" : "split-divider-row");
    handle.tabIndex = 0;
    handle.setAttribute("role", "separator");
    handle.setAttribute("aria-orientation", horizontal(node) ? "vertical" : "horizontal");
    handle.setAttribute("aria-label", "Resize adjacent conversations");
    handle.title = "Drag to resize · Double-click to reset · Arrow keys to resize";
    handle.addEventListener("pointerdown", event => {
      if (!event.isPrimary || event.button !== 0 || candidate || closing || resizing) return;
      event.preventDefault();
      handle.focus({preventScroll: true});
      const coord = horizontal(node) ? event.clientX : event.clientY;
      resizing = {node, handle, pointer: event.pointerId, original: node.ratio ?? .5,
        offset: coord - node.geometry.divider};
      document.body.classList.add("split-resizing");
      document.body.classList.toggle("split-resizing-row", !horizontal(node));
      try { handle.setPointerCapture(event.pointerId); } catch { endResize(true); }
    });
    handle.addEventListener("pointermove", event => {
      if (resizing?.handle !== handle || resizing.pointer !== event.pointerId) return;
      const {start, extent} = node.geometry;
      if (extent <= 0) return;
      const coord = horizontal(node) ? event.clientX : event.clientY;
      node.ratio = clamp(node, (coord - resizing.offset - start) / extent, extent);
      update();
    });
    handle.addEventListener("pointerup", event => {
      if (resizing?.pointer === event.pointerId) endResize();
    });
    handle.addEventListener("pointercancel", event => {
      if (resizing?.pointer === event.pointerId) endResize(true);
    });
    handle.addEventListener("lostpointercapture", () => {
      if (resizing?.handle === handle) endResize(true);
    });
    handle.addEventListener("dblclick", () => { node.ratio = .5; update(); });
    handle.addEventListener("keydown", event => {
      const neg = horizontal(node) ? "ArrowLeft" : "ArrowUp";
      const pos = horizontal(node) ? "ArrowRight" : "ArrowDown";
      const {extent, ratio} = node.geometry;
      if (![neg, pos, "Home", "End", "Enter"].includes(event.key)) return;
      event.preventDefault();
      const delta = (event.shiftKey ? .1 : .025) * (event.key === neg ? -1 : 1);
      node.ratio = clamp(node, event.key === "Home" ? 0 : event.key === "End" ? 1
        : event.key === "Enter" ? .5 : ratio + delta, extent);
      update();
    });
    handles.set(node, handle);
    grid.append(handle);
    return handle;
  }
  function layout(node, live, rect, x=0, y=0, w=rect.width, h=rect.height, depth=0) {
    if (node.leaf) {
      Object.assign(node.leaf.style, {left: x+"px", top: y+"px", width: w+"px", height: h+"px"});
      return;
    }
    const across = horizontal(node), extent = across ? w : h;
    const ratio = clamp(node, node.ratio ?? .5, extent), first = extent * ratio;
    const start = across ? rect.left + x : rect.top + y;
    node.geometry = {start, extent, ratio, divider: start + first};
    const handle = handles.get(node) || createHandle(node);
    live.add(node);
    const [lo, hi] = bounds(node, extent);
    handle.setAttribute("aria-valuemin", String(Math.round(lo * 100)));
    handle.setAttribute("aria-valuemax", String(Math.round(hi * 100)));
    handle.setAttribute("aria-valuenow", String(Math.round(ratio * 100)));
    Object.assign(handle.style, {left: (x + (across ? first : 0))+"px",
      top: (y + (across ? 0 : first))+"px", width: (across ? 10 : w)+"px",
      height: (across ? h : 10)+"px", zIndex: String(48-depth)});
    layout(node.children[0], live, rect, x, y, across ? first : w, across ? h : first, depth+1);
    layout(node.children[1], live, rect, x + (across ? first : 0), y + (across ? 0 : first),
      across ? w-first : w, across ? h : h-first, depth+1);
  }
  const leaves = () => [...grid.querySelectorAll(".split-leaf")];
  const update = () => {
    const split = active.size > 0;
    grid.classList.toggle("has-splits", split);
    closeButton.hidden = !split;
    const live = new Set();
    // A single pane follows the grid immediately, before the deferred resize observer.
    if (!split) Object.assign(primary.style, {left: "0", top: "0", width: "100%", height: "100%"});
    else layout(tree, live, grid.getBoundingClientRect());
    for (const [node, handle] of handles) {
      if (!live.has(node)) { handle.remove(); handles.delete(node); }
    }
  };
  observeLayout(grid, update);
  window.addEventListener("blur", () => endResize(true));
  document.addEventListener("keydown", event => {
    if (resizing && event.key === "Escape") { event.preventDefault(); endResize(true); }
  });
  function clearPreview() {
    preview?.removeAttribute("data-edge");
    preview = null;
  }
  function reset() {
    const pointer = candidate?.pointer;
    candidate = null;
    dragged = null;
    grid.classList.remove("split-dragging");
    document.body.classList.remove("session-dragging");
    clearPreview();
    if (pointer !== undefined && grid.hasPointerCapture(pointer)) grid.releasePointerCapture(pointer);
  }
  function dropLayer(leaf) {
    const layer = document.createElement("div");
    layer.className = "split-drop";
    layer.setAttribute("aria-hidden", "true");
    leaf.append(layer);
  }
  function targetAt(x, y) {
    for (const leaf of leaves()) {
      const r = leaf.getBoundingClientRect();
      if (x < r.left || x >= r.right || y < r.top || y >= r.bottom || !r.width || !r.height) continue;
      const dx = (x - r.left) / r.width, dy = (y - r.top) / r.height;
      const edges = [["left", dx], ["right", 1-dx], ["top", dy], ["bottom", 1-dy]];
      edges.sort((a, b) => a[1] - b[1]);
      return {leaf, edge: !view.session ? "full" : edges[0][0]};
    }
    return null;
  }
  function showPreview(target) {
    const layer = target?.leaf.querySelector(".split-drop");
    if (layer !== preview) clearPreview();
    if (!layer) return;
    preview = layer;
    layer.dataset.edge = target.edge;
  }
  dropLayer(primary);
  function bindRow(row, id, title) {
    // Pointer events avoid relying on the window manager's native drag-and-drop protocol (notably Wayland).
    row.dataset.splitSession = id;
    row.dataset.splitTitle = title || "";
    row.draggable = false;
  }
  document.addEventListener("pointerdown", event => {
    suppressClick = false;
    if (candidate || resizing || !event.isPrimary || event.button !== 0 || event.pointerType === "touch") return;
    const row = event.target.closest("#sessions [data-split-session]");
    if (!row || event.target.closest("button")) return;
    const id = row.dataset.splitSession;
    if (!id || id === view.session || active.has(id)) return;
    candidate = {id, title: row.dataset.splitTitle || row.title, pointer: event.pointerId,
      x: event.clientX, y: event.clientY};
  }, true);
  document.addEventListener("pointermove", event => {
    if (!candidate || event.pointerId !== candidate.pointer) return;
    if (!(event.buttons & 1)) { reset(); return; }
    if (!dragged) {
      if (Math.hypot(event.clientX - candidate.x, event.clientY - candidate.y) < 7) return;
      suppressClick = true;
      if (active.size >= MAX - 1) { toast("At most four sessions can be shown."); reset(); return; }
      dragged = candidate;
      grid.classList.add("split-dragging");
      document.body.classList.add("session-dragging");
      // Capture in the stable parent, so the pointer still works over embedded sessions and rerendered rows.
      try { grid.setPointerCapture(event.pointerId); } catch { /* pointer already ended */ }
    }
    event.preventDefault();
    showPreview(targetAt(event.clientX, event.clientY));
  }, true);
  document.addEventListener("pointerup", event => {
    if (!candidate || event.pointerId !== candidate.pointer) return;
    const target = dragged && targetAt(event.clientX, event.clientY);
    const session = dragged;
    if (dragged) event.preventDefault();
    reset();
    if (target && session) open(session.id, session.title, target.leaf, target.edge);
  }, true);
  document.addEventListener("pointercancel", event => {
    if (candidate?.pointer === event.pointerId) reset();
  }, true);
  grid.addEventListener("lostpointercapture", event => {
    if (candidate?.pointer === event.pointerId) reset();
  });
  window.addEventListener("blur", () => { if (candidate) reset(); });
  document.addEventListener("click", event => {
    if (!suppressClick || !event.detail) return;
    suppressClick = false;
    event.preventDefault();
    event.stopImmediatePropagation();
  }, true);
  document.addEventListener("keydown", event => { if (event.key === "Escape" && candidate) reset(); });
  function focusSession(id) {
    const node = active.get(id);
    if (!node || id === promoting) return false;
    node.frame.contentWindow?.focus();
    node.frame.focus();
    return true;
  }
  function open(id, title, target = primary, edge = "right") {
    if (!/^[A-Za-z0-9_.-]+$/.test(id) || id === view.session || focusSession(id)) return false;
    if (!view.session) { void guard(openSession)(id); return true; }
    if (closing || resizing || active.size >= MAX - 1) { toast("At most four sessions can be shown."); return false; }
    if (!leaves().includes(target) || !["left","right","top","bottom"].includes(edge)) return false;
    const leaf = document.createElement("div");
    leaf.className = "split-leaf split-secondary";
    const frame = document.createElement("iframe");
    frame.title = title || "Conversation";
    frame.src = "/pane#" + encodeURIComponent(id);
    leaf.append(frame);
    dropLayer(leaf);
    const children = edge === "left" || edge === "top" ? [{leaf}, {leaf: target}] : [{leaf: target}, {leaf}];
    tree = replace(tree, target, {axis: ["left","right"].includes(edge) ? "horizontal" : "vertical", ratio: .5, children});
    grid.append(leaf);
    active.set(id, { leaf, frame });
    update();
    return true;
  }
  async function remove(id) {
    const node = active.get(id);
    if (!node || closing || resizing) return false;
    closing = true;
    node.frame.inert = true;
    try {
      const page = node.frame.contentWindow;
      if (!page || typeof page.flushPaneDraft !== "function" || !await page.flushPaneDraft()) {
        toast("Draft could not be saved. Keep this pane open and retry.");
        return false;
      }
      tree = prune(tree, node.leaf);
      node.leaf.remove();
      active.delete(id);
      update();
      return true;
    } catch {
      toast("Could not close this pane safely. Try again.");
      return false;
    } finally {
      node.frame.inert = false;
      closing = false;
    }
  }
  async function closePrimary() {
    if (closing || resizing || !active.size) return false;
    const [id, next] = active.entries().next().value;
    const old = view.session, page = next.frame.contentWindow;
    closing = true;
    closeButton.disabled = true;
    main.inert = true;
    $("side").inert = true;
    next.frame.inert = true;
    let stopped = false, switchStarted = false;
    try {
      if (!page || typeof page.flushPaneDraft !== "function" || !await flushPaneDraft() || !await page.flushPaneDraft()) {
        toast("Draft could not be saved. Keep the panes open and retry.");
        return false;
      }
      const saved = page.paneDraftSnapshot(id);
      if (!saved) { toast("Wait for the other conversation to finish loading."); return false; }
      importPaneDraft(id, saved);
      promoting = id;                 // bypass only the duplicate-pane focus while adopting it
      page.stopListening();           // close the view's stream, never cancel its agent
      stopped = true;
      switchStarted = true;
      if (!await openSession(id)) throw new Error("Could not open the remaining conversation.");
      tree = replace(prune(tree, primary), next.leaf, {leaf: primary});
      next.leaf.remove();
      active.delete(id);
      update();
      return true;
    } catch {
      // The failed switch must not remove either pane or leave its agent disconnected from the view.
      if (switchStarted && old) await guard(openSession)(old);
      if (stopped) await page.openSession(id).catch(() => {});
      toast("Could not close this pane safely. Try again.");
      return false;
    } finally {
      promoting = null;
      closing = false;
      closeButton.disabled = false;
      main.inert = false;
      $("side").inert = false;
      next.frame.inert = false;
      $("input").focus();
    }
  }
  closeButton.addEventListener("click", () => { void closePrimary(); });
  function openRelated(id, title) {
    if (id === view.session) { window.focus(); $("title").focus(); return true; }
    return focusSession(id) || open(id, title);
  }
  window.freehandSplit = { bindRow, open, focusSession, openRelated, close: remove };
  // Rows drawn while this script was loading are also draggable.
  document.querySelectorAll("[data-split-session]").forEach(row => bindRow(row, row.dataset.splitSession, row.title));
})();
