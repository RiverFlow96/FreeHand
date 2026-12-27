// Deterministic Git DAG layout. This module neither runs tools nor calls model APIs.
"use strict";
(() => {
  function layout(commits) {
    const lanes = [], rows = [];
    let color = 0, width = 1;
    const reserve = oid => {
      const free = lanes.indexOf(null);
      const index = free < 0 ? lanes.length : free;
      lanes[index] = {oid, color: color++ % 8};
      return index;
    };
    for (const commit of commits) {
      const before = lanes.slice();
      let at = lanes.findIndex(lane => lane?.oid === commit.oid);
      if (at < 0) at = reserve(commit.oid);
      const node = lanes[at];
      lanes[at] = null;
      const edges = [];
      // Unconsumed lanes run straight through this row.
      before.forEach((lane, i) => {
        if (lane && i !== at) edges.push({from: i, to: i, color: lane.color, type: "through"});
      });
      if (before[at]) edges.push({from: at, to: at, color: node.color, type: "incoming"});
      commit.parents.forEach((parent, i) => {
        let target = lanes.findIndex(lane => lane?.oid === parent);
        if (target < 0) {
          if (i === 0 && lanes[at] === null) {
            target = at;
            lanes[target] = {oid: parent, color: node.color};
          } else target = reserve(parent);
        }
        edges.push({from: at, to: target, color: lanes[target].color, type: "parent", oid: parent});
      });
      width = Math.max(width, before.length, lanes.length);
      while (lanes.length && lanes.at(-1) === null) lanes.pop();
      rows.push({oid: commit.oid, at, color: node.color, edges});
    }
    return {rows, width, pending: lanes.filter(Boolean).map(lane => lane.oid)};
  }

  const svg = (tag, attrs) => {
    const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
    return node;
  };
  function picture(row, width, head) {
    const x = i => i * 14 + 10;
    const panel = svg("svg", {width: width * 14 + 6, height: 36, viewBox: `0 0 ${width * 14 + 6} 36`,
      class: "git-graph-lanes", "aria-hidden": "true"});
    for (const edge of row.edges) {
      const start = x(edge.from), end = x(edge.to);
      const d = edge.type === "through" ? `M${start} 0 V36`
        : edge.type === "incoming" ? `M${start} 0 V18`
        : start === end ? `M${start} 18 V36`
        : `M${start} 18 C${start} 29 ${end} 24 ${end} 36`;
      panel.append(svg("path", {d, class: `git-graph-edge lane-${edge.color}`, fill: "none"}));
    }
    panel.append(svg("circle", {cx: x(row.at), cy: 18, r: head ? 5 : 3.8,
      class: `git-graph-node lane-${row.color}${head ? " is-head" : ""}`}));
    return panel;
  }

  function mount(host, {request, active, state, stashes, copy, fallback}) {
    const node = (tag, cls, value) => {
      const n = document.createElement(tag);
      if (cls) n.className = cls;
      if (value !== undefined) n.textContent = value;
      return n;
    };
    const action = (label, fn) => {
      const b = node("button", "btn", label);
      b.type = "button";
      b.addEventListener("click", fn);
      return b;
    };
    const wrap = node("div", "git-graph"), toolbar = node("div", "git-graph-toolbar");
    const scope = node("select");
    scope.setAttribute("aria-label", "History scope");
    for (const [id, name] of [["all", "All refs"], ["current", "Current branch"]]) {
      const option = node("option", "", name);
      option.value = id; scope.append(option);
    }
    scope.value = state.scope || "all";
    const search = node("input");
    search.type = "search"; search.placeholder = "Find loaded commits";
    search.setAttribute("aria-label", search.placeholder);
    const status = node("p", "git-graph-status");
    status.setAttribute("role", "status");
    const list = node("div", "git-graph-list"), more = action("Load 100 more", () => load(true));
    const detail = node("section", "git-graph-detail");
    let version = 0, detailVersion = 0, data = null;
    const live = () => wrap.isConnected && active();
    const refresh = action("Refresh", () => load());
    toolbar.append(scope, search, refresh);
    const stashText = node("pre", "", stashes.join("\n") || "No stashes");
    wrap.append(toolbar, status, list, more, detail, node("h3", "", "Stashes"), stashText);
    host.replaceChildren(wrap);
    more.hidden = true;

    function highlight() {
      const term = search.value.trim().toLocaleLowerCase();
      let found = null, count = 0;
      for (const b of list.children) {
        const matches = !!term && b.dataset.search.includes(term);
        b.classList.toggle("match", matches);
        if (matches) { count++; found ||= b; }
      }
      status.textContent = term ? `${count} matches among loaded commits` : summary();
      if (found) found.scrollIntoView({block: "nearest"});
    }
    function summary() {
      return data ? `${data.commits.length} commits${data.shallow ? " · shallow history" : ""}`
        + (data.capped ? " · display limit reached" : "") : "";
    }
    async function select(commit) {
      state.oid = commit.oid;
      for (const b of list.children) {
        b.setAttribute("aria-pressed", String(b.dataset.oid === state.oid));
      }
      const ticket = ++detailVersion;
      const header = node("div", "git-graph-detail-head");
      header.append(node("strong", "", commit.subject),
        action("Copy SHA", () => copy(commit.oid)));
      const meta = node("p", "", `${commit.oid.slice(0, 12)} · ${commit.author} · ${new Date(commit.time * 1000).toLocaleString()}`);
      meta.title = commit.oid;
      const patch = node("pre", "git-patch", "Loading commit…");
      patch.tabIndex = 0;
      detail.replaceChildren(header, meta, patch);
      try {
        const found = await request("git-commit", {commit: commit.oid});
        if (live() && ticket === detailVersion) patch.textContent = found.patch + (found.cut ? "\n[Truncated]" : "");
      } catch (err) {
        if (live() && ticket === detailVersion) patch.textContent = err.message;
      }
    }
    function draw() {
      const position = list.scrollTop;
      const {rows, width} = layout(data.commits);
      const names = new Map();
      for (const ref of data.refs) {
        if (!names.has(ref.oid)) names.set(ref.oid, []);
        names.get(ref.oid).push(ref);
      }
      const fragment = document.createDocumentFragment();
      data.commits.forEach((commit, i) => {
        const b = node("button", "git-graph-row");
        b.type = "button"; b.dataset.oid = commit.oid;
        const head = commit.oid === data.head.oid;
        const meta = node("span", "git-graph-meta"), badges = node("span", "git-graph-refs");
        const refs = names.get(commit.oid) || [];
        if (head) badges.append(node("span", "git-graph-ref head", "HEAD"));
        for (const ref of refs) {
          const badge = node("span", "git-graph-ref " + ref.kind, ref.label);
          badge.title = ref.name; badges.append(badge);
        }
        b.title = `${commit.subject}\n${commit.oid}\n${commit.author}\n${refs.map(r => r.name).join("  ")}`;
        b.setAttribute("aria-pressed", String(commit.oid === state.oid));
        b.setAttribute("aria-label", [commit.subject, commit.oid.slice(0, 8), commit.author,
          ...refs.map(r => r.label), head ? "HEAD" : ""].join(" "));
        b.dataset.search = b.title.toLocaleLowerCase();
        meta.append(node("span", "git-graph-subject", commit.subject || "(empty subject)"),
          node("code", "git-graph-sha", commit.oid.slice(0, 8)), badges);
        b.append(picture(rows[i], width, head), meta);
        b.addEventListener("click", () => select(commit));
        fragment.append(b);
      });
      list.replaceChildren(fragment);
      list.scrollTop = position;
      status.textContent = data.commits.length ? summary() : "No commits yet.";
      more.hidden = !data.has_more || data.capped;
      if (search.value) highlight();
      const selected = data.commits.find(c => c.oid === state.oid);
      if (selected) select(selected);
      else { detailVersion++; detail.replaceChildren(); }
    }
    async function load(append = false) {
      const ticket = ++version;
      status.textContent = "Loading history…";
      more.disabled = refresh.disabled = true;
      const query = {scope: scope.value, limit: append && data ? Math.min(data.limit + 100, 1000) : 100};
      if (append && data) query.snapshot = data.snapshot;
      state.scope = scope.value;
      try {
        const value = await request("git-graph", query);
        if (!live() || ticket !== version) return;
        data = value;
        draw();
      } catch (err) {
        if (!live() || ticket !== version) return;
        // A development frontend may have been reloaded before its older server.
        if (err.httpStatus === 404 && fallback && !data) { fallback(); return; }
        status.textContent = err.message + " · Refresh to try again.";
      } finally {
        if (live() && ticket === version) more.disabled = refresh.disabled = false;
      }
    }
    scope.addEventListener("change", () => { state.oid = null; data = null; list.replaceChildren(); load(); });
    search.addEventListener("input", highlight);
    load();
    return {refresh: () => { if (live()) load(); }};
  }
  globalThis.FreehandGitGraph = {layout, mount};
})();
