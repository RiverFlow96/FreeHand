const assert = require("node:assert/strict");
const { test } = require("node:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { execFileSync } = require("node:child_process");
const { createSourceUpdates, samePath, sameCheckout } = require("../desktop/source-updates");
const REPO = "https://github.com/RiverFlow96/Threadcrest.git";
const branch = "feat/session-agent-visibility";
test("checkout identity is normalized using the host path rules", () => {
  assert.ok(samePath("D:/a/Threadcrest", "d:\\a\\Threadcrest", path.win32));
  assert.ok(!samePath("D:/a/Threadcrest", "D:/a/Threadcrest-other", path.win32));
  assert.ok(!samePath("/work/Threadcrest", "/work/threadcrest", path.posix));
});

function fixture(t, opts = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "threadcrest-source-update-"));
  t.after(() => fs.rmSync(dir, {recursive: true, force: true}));
  const upstream = path.join(dir, "upstream"), root = path.join(dir, "local");
  // A disposable local Git repo must not inherit runner URL rewrites, aliases or identity.
  const config = path.join(dir, "gitconfig");
  fs.writeFileSync(config, "");
  const env = {...process.env};
  for (const key of Object.keys(env)) if (key.startsWith("GIT_")) delete env[key];
  Object.assign(env, {GIT_CONFIG_GLOBAL: config, GIT_CONFIG_NOSYSTEM: "1", GIT_TERMINAL_PROMPT: "0"});
  const git = (cwd, ...args) => execFileSync("git", args, {cwd, env, encoding: "utf8", stdio: ["ignore","pipe","pipe"]}).trim();
  fs.mkdirSync(upstream);
  git(upstream, "init", "-b", branch);
  for (const [key, value] of [["user.name", "Fixture"], ["user.email", "fixture@example.invalid"]]) {
    git(upstream, "config", key, value);
  }
  fs.writeFileSync(path.join(upstream, "app.js"), "before");
  git(upstream, "add", ".");
  git(upstream, "commit", "-m", "initial");
  git(dir, "clone", upstream, root);
  git(root, "remote", "set-url", "origin", REPO);
  const head = git(root, "rev-parse", "HEAD");
  if (!opts.current) {
    fs.writeFileSync(path.join(upstream, opts.deps ? "uv.lock" : "app.js"), "after");
    git(upstream, "add", ".");
    git(upstream, "commit", "-m", "update");
  }
  const target = git(upstream, "rev-parse", "HEAD");
  const link = path.join(dir, "linked");
  if (opts.linked) fs.symlinkSync(root, link, process.platform === "win32" ? "junction" : "dir");
  const calls = [];
  let health = {busy: false, terminals: 0};
  const check = createSourceUpdates({root: opts.linked ? link : root, git: async (...args) => {
    calls.push(args[0]);
    // Only substitute the transport: every Git operation is exercised locally.
    return git(root, ...args.map(arg => arg === REPO ? upstream.replace(/\\/g, "/") : arg));
  }, health: async () => health,
  showDialog: async () => { calls.push("dialog"); return {response: opts.later ? 1 : 0}; },
  freezeAndSave: async () => { calls.push("save"); return !opts.refuseSave; },
  unfreeze: async () => calls.push("unfreeze"),
  stopService: async () => { calls.push("shutdown"); if (opts.refuseStop) throw Error("busy"); },
  recoverService: async () => calls.push("recover"),
  relaunch: () => calls.push("relaunch")});
  return {root, head, target, check, calls, git: (...args) => git(root, ...args),
    health: value => { health = value; }};
}

const callsSummary = f => "Git/service stages: " + f.calls.join(", ");
const assertUpdate = (f, update, pattern) => assert.match(update.message, pattern,
  update.message + " | " + callsSummary(f));
test("source update fetches only the checked branch, fast-forwards and restarts after saving", async t => {
  const f = fixture(t);
  const check = f.check();
  assert.equal(f.check(), check); // UI and native menu cannot start concurrent updates
  assertUpdate(f, await check, /Updated Threadcrest/);
  assert.equal(f.git("rev-parse", "HEAD"), f.target);
  assert.equal(fs.readFileSync(path.join(f.root, "app.js"), "utf8"), "after");
  assert.ok(f.calls.indexOf("save") < f.calls.indexOf("shutdown"));
  assert.ok(f.calls.indexOf("shutdown") < f.calls.indexOf("merge"));
  assert.equal(f.calls.at(-1), "relaunch");
});
test("a checkout reached through a directory link updates the real repository", async t => {
  const f = fixture(t, {linked:true});
  assert.ok(sameCheckout(f.git("rev-parse", "--show-toplevel"), f.root));
  assertUpdate(f, await f.check(), /Updated Threadcrest/);
  assert.equal(f.git("rev-parse", "HEAD"), f.target);
});
test("unchanged, postponed, dependency changes, dirty checkout, busy service and terminal never merge", async t => {
  for (const [opts, adjust, pattern] of [
    [{current: true}, () => {}, /up to date/],
    [{later: true}, () => {}, /postponed/],
    [{deps: true}, () => {}, /dependencies changed/],
    [{}, f => fs.writeFileSync(path.join(f.root, "app.js"), "user changes"), /Commit or stash/],
    [{}, f => f.health({busy:true, terminals:0}), /running agents/],
    [{}, f => f.health({busy:false, terminals:1}), /integrated terminals/],
    [{refuseSave:true}, () => {}, /Drafts could not/],
    [{refuseStop:true}, () => {}, /could not be completed/],
  ]) {
    const f = fixture(t, opts);
    adjust(f);
    assertUpdate(f, await f.check(), pattern);
    assert.equal(f.git("rev-parse", "HEAD"), f.head);
    assert.ok(!f.calls.includes("merge"));
    assert.ok(!f.calls.includes("relaunch"));
  }
});
test("refuses divergent history and a non-Threadcrest remote", async t => {
  const f = fixture(t);
  f.git("config", "user.name", "Fixture");
  f.git("config", "user.email", "fixture@example.invalid");
  fs.writeFileSync(path.join(f.root, "app.js"), "diverged");
  f.git("commit", "-am", "local change");
  const head = f.git("rev-parse", "HEAD");
  assertUpdate(f, await f.check(), /diverged or is ahead/);
  assert.equal(f.git("rev-parse", "HEAD"), head);
  f.git("remote", "set-url", "origin", "https://example.invalid/other");
  assert.match((await f.check()).message, /could not be completed/);
  assert.ok(!f.calls.includes("merge"));
});
