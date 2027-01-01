"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const source = fs.readFileSync(process.argv[2], "utf8");

function setup(split = false) {
  const requests = [], opened = [], timers = new Map(), events = {}, nodes = {};
  let sequence = 0;
  const document = {
    activeElement: null,
    createElement: tag => new Node(tag),
    getElementById: id => nodes[id],
  };
  class Node {
    constructor(tag) {
      Object.assign(this, {tag, children: [], hidden: true, dataset: {}, attrs: {}, cls: new Set(), events: {}});
      this.classList = {toggle: (key, on) => on ? this.cls.add(key) : this.cls.delete(key)};
    }
    setAttribute(key, value) { this.attrs[key] = value; }
    set textContent(value) { this.value = value; this.children = []; }
    get textContent() { return (this.value || "") + this.children.map(n => n.textContent).join(""); }
    append(...nodes) { this.children.push(...nodes); }
    prepend(...nodes) { this.children.unshift(...nodes); }
    replaceChildren(...nodes) { this.children = nodes; this.value = ""; }
    contains(node) { return this === node || this.children.some(child => child.contains(node)); }
    querySelectorAll(tag) {
      return this.children.flatMap(c => [...(c.tag === tag ? [c] : []), ...c.querySelectorAll(tag)]);
    }
    addEventListener(name, cb) { this.events[name] = cb; }
    focus() { document.activeElement = this; }
    click() { (this.events.click || this.onclick)?.(); }
  }
  for (const name of ["agents-toggle", "agents-panel", "agents-count", "agents-list", "agents-detail",
    "tasks-toggle", "tasks-toggle-count", "task-board", "task-list", "task-count", "task-progress", "task-summary",
    "drawer-body", "task-partners"]) {
    nodes[name] = new Node(name === "agents-toggle" ? "button" : "div");
  }
  const view = {session: "parent", state: {busy: false}, drawer: null};
  const win = {freehandSplit: {open: id => opened.push(["split", id])},
    parent: {freehandSplit: {openRelated: id => opened.push(["related", id])}}};
  const ctx = vm.createContext({
    document, view, icon: name => new Node(name), splitSession: split ? "parent" : null,
    atWork: state => state?.busy, guard: fn => fn, openSession: id => opened.push(["main", id]),
    window: win,
    openDrawer: (kind, title, tools, body) => {
      view.drawer = kind; nodes["drawer-body"].replaceChildren(...body); win.freehandTasks.syncDrawer();
    },
    closeDrawer: () => { view.drawer = null; win.freehandTasks.syncDrawer(); },
    api: url => new Promise((resolve, reject) => requests.push({url, resolve, reject})),
    setTimeout: (fn, delay) => { timers.set(++sequence, {fn, delay}); return sequence; },
    clearTimeout: timer => timers.delete(timer),
    addEventListener: (name, cb) => { events[name] = cb; },
    console,
  });
  vm.runInContext(source, ctx);
  return {requests, nodes, timers, events, opened, view, document};
}
const tick = () => new Promise(resolve => setImmediate(resolve));
const child = {id:"child", title:"<script>hello</script>", launch_model:"worker", launch_effort:"low",
  status:"running"};
child.task_id = "develop";
child.progress = {state: "working", detail: "Checking validation", updated_at: Date.now() / 1000};
child.last_activity = Date.now() / 1000;
const result = {parent:null, children:[child], total:1, running:1,
  tasks:[{id:"develop", title:"<script>Implement</script>", status:"in_progress"}]};

(async () => {
  const a = setup(), {nodes, requests, timers, view, events, opened} = a;
  assert.equal(requests[0].url, "/api/sessions/parent/agents");
  requests[0].resolve(result);
  await tick();
  assert.equal(nodes["agents-toggle"].hidden, false);
  assert.equal(nodes["agents-count"].textContent, "Agents 1");
  assert.equal(nodes["task-board"].hidden, false);
  assert.equal(nodes["task-count"].textContent, "0/1");
  assert.equal(nodes["task-progress"].max, 1);
  assert.equal(nodes["task-progress"].value, 0);
  assert.equal(nodes["tasks-toggle-count"].textContent, "Tasks 0/1");
  assert.equal(view.drawer, null);
  nodes["tasks-toggle"].click();
  assert.equal(view.drawer, "session-tasks");
  assert.equal(nodes["tasks-toggle"].attrs["aria-expanded"], "true");
  assert.equal(nodes["drawer-body"].children[0], nodes["task-board"]);
  assert.match(nodes["task-partners"].textContent, /Checking validation/);
  assert.match(nodes["task-partners"].textContent, /Activity just now/);
  assert.match(nodes["task-summary"].textContent, /0Completed1In progress0Pending0Blocked/);
  assert.match(nodes["task-list"].textContent, /<script>Implement<\/script>In progress/);
  nodes["tasks-toggle"].click();
  assert.equal(view.drawer, null);
  assert.equal(nodes["tasks-toggle"].attrs["aria-expanded"], "false");
  assert.equal(nodes["task-list"].querySelectorAll("script").length, 0);
  assert.equal(nodes["agents-panel"].hidden, true);
  nodes["agents-toggle"].click();
  assert.equal(nodes["agents-panel"].hidden, false);
  assert.match(nodes["agents-list"].textContent, /<script>hello<\/script>worker · lowRunning/);
  assert.equal(nodes["agents-list"].querySelectorAll("script").length, 0);
  const buttons = nodes["agents-list"].querySelectorAll("button");
  buttons[0].click();
  buttons[1].click();
  assert.deepEqual(opened,[["main","child"],["split","child"]]);
  assert.equal([...timers.values()][0].delay, 2500);
  // Start a poll, then navigate before its answer. The stale response must never change the new panel.
  const next = [...timers.values()][0];
  timers.clear();
  next.fn();
  assert.equal(requests.length,2);
  view.session = "other";
  events["freehand-state"]();
  assert.equal(nodes["agents-toggle"].hidden,true);
  assert.equal(requests.length,3);
  requests[2].resolve({parent:null,children:[],total:0,running:0,tasks:[]});
  await tick();
  requests[1].resolve(result);
  await tick();
  assert.equal(nodes["agents-toggle"].hidden,false);
  assert.equal(nodes["agents-count"].textContent,"Agents 0");
  assert.equal(nodes["agents-list"].textContent,"");
  assert.equal(nodes["task-list"].textContent,"No tasks recorded for this session.");
  assert.equal(nodes["task-count"].textContent, "0/0");
  assert.equal(nodes["task-partners"].textContent, "No delegated agent in this session.");
  assert.equal(nodes["tasks-toggle-count"].textContent, "Tasks");
  assert.equal([...timers.values()][0].delay,20000);
  view.state.busy = true;
  events["freehand-state"]();
  assert.equal(requests.length,4);
  requests[3].reject({httpStatus:404});
  await tick();
  assert.equal(timers.size,0); // a native-preview server without the endpoint does not get hammered

  const b = setup(true);
  b.requests[0].resolve({parent:{id:"root",title:"Parent"},children:[],running:0,total:0,
    tasks:[{id:"other",title:"Child task",status:"completed"}]});
  await tick();
  b.nodes["tasks-toggle"].click();
  assert.equal(b.view.drawer,"session-tasks");
  assert.equal(b.nodes["task-count"].textContent,"1/1");
  assert.equal(b.nodes["task-progress"].value,1);
  b.nodes["tasks-toggle"].click();
  b.nodes["agents-toggle"].click();
  b.nodes["agents-list"].querySelectorAll("button")[0].click();
  assert.deepEqual(b.opened,[["related","root"]]);
  process.stdout.write("ok\n");
})().catch(error => { console.error(error); process.exitCode=1; });
