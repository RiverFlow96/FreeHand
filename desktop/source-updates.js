// Source installations track their own branch, not the packaged release version.
const { execFile } = require("node:child_process");
const { promisify } = require("node:util");
const path = require("node:path");
const { realpathSync } = require("node:fs");
const run = promisify(execFile);
const REPO = "https://github.com/RiverFlow96/Threadcrest.git";
const ORIGINS = new Set([REPO, REPO.slice(0, -4), "https://github.com/RiverFlow96/FreeHand.git",
  "https://github.com/RiverFlow96/FreeHand", "git@github.com:RiverFlow96/Threadcrest.git",
  "git@github.com:RiverFlow96/FreeHand.git"]);
const sha = /^[0-9a-f]{40}$/;
const samePath = (a, b, paths = path) => paths.relative(paths.resolve(a), paths.resolve(b)) === "";
const sameCheckout = (a, b) => samePath(realpathSync.native(a), realpathSync.native(b));
const dependencies = /^(uv\.lock|pyproject\.toml|\.python-version|desktop\/(package(-lock)?\.json|\.npmrc))$/;
const result = message => ({message});

function createSourceUpdates({root, showDialog, health, freezeAndSave, unfreeze, stopService, recoverService,
  relaunch, git = async (...args) => (await run("git", args, {cwd: root, windowsHide: true,
    timeout: 60000, maxBuffer: 1024 * 1024, env: {...process.env, GIT_TERMINAL_PROMPT: "0"}})).stdout.trim()}) {
  let checking = null;
  async function inspect() {
    if (!sameCheckout(await git("rev-parse", "--show-toplevel"), root)
      || !ORIGINS.has(await git("remote", "get-url", "origin"))) throw new Error("Not the Threadcrest source checkout");
    const branch = await git("symbolic-ref", "--quiet", "--short", "HEAD");
    const head = await git("rev-parse", "HEAD");
    if (!branch || !sha.test(head)) throw new Error("No current branch");
    await git("check-ref-format", "refs/heads/" + branch);
    return {branch, head};
  }
  const clean = async () => !(await git("status", "--porcelain", "--untracked-files=no"));
  const idle = async () => {
    const status = await health();
    return status.busy === false && status.terminals === 0;
  };
  async function check() {
    let frozen = false, stopped = false, done = false, stage = "verify checkout";
    try {
      const {branch, head} = await inspect(), ref = "refs/heads/" + branch;
      stage = "check remote branch";
      const remote = (await git("ls-remote", "--exit-code", REPO, ref)).split(/\s+/);
      if (remote.length !== 2 || !sha.test(remote[0]) || remote[1] !== ref) {
        return result("The current branch could not be verified on Threadcrest's GitHub repository.");
      }
      const target = remote[0];
      if (target === head) return result("Your source branch is up to date.");
      stage = "check working tree";
      if (!await clean()) return result("Update available. Commit or stash tracked changes before updating.");
      // Fetch Git objects only. No install, branch switch, reset or merge occurs during discovery.
      stage = "fetch Git objects";
      await git("fetch", "--no-tags", "--no-recurse-submodules", REPO, ref);
      if (await git("rev-parse", "FETCH_HEAD") !== target) return result("The branch moved. Check again.");
      try { await git("merge-base", "--is-ancestor", head, target); }
      catch { return result("Your branch has diverged or is ahead. No update was applied; review Git history."); }
      stage = "inspect changed files";
      const changed = (await git("diff", "--name-only", head, target)).split(/\r?\n/);
      if (changed.some(file => dependencies.test(file))) {
        return result("Update available, but dependencies changed. Close Threadcrest and use git pull --ff-only, "
          + "uv sync --locked --extra dev, then npm ci in desktop. No files were changed.");
      }
      stage = "check running sessions";
      if (!await idle()) return result("Update available. Finish running agents and close integrated terminals first.");
      stage = "confirm update";
      const answer = await showDialog({type: "info", message: "Threadcrest source update available",
        detail: `${branch}: ${head.slice(0, 7)} → ${target.slice(0, 7)}. Only changed files are updated. `
          + "All drafts will be saved and Threadcrest will restart.",
        buttons: ["Update and restart", "Later"], cancelId: 1, defaultId: 1});
      if (answer.response !== 0) return result("Update postponed.");
      stage = "recheck checkout";
      const current = await inspect();
      if (current.head !== head || current.branch !== branch || !await clean() || !await idle()) {
        return result("The checkout or service changed. No update applied; try again when idle.");
      }
      stage = "save drafts";
      frozen = true;
      if (!await freezeAndSave()) return result("Drafts could not be saved. No update was applied.");
      if (!await idle()) return result("A session or terminal became active. No update was applied.");
      stage = "stop service";
      await stopService(); // the backend itself refuses shutdown while an agent is running
      stopped = true;
      stage = "verify checkout before merge";
      const final = await inspect();
      if (final.head !== head || final.branch !== branch || !await clean()) {
        return result("The source checkout changed. No update was applied.");
      }
      stage = "fast-forward";
      await git("merge", "--ff-only", "--no-overwrite-ignore", "--no-edit", target);
      if (await git("rev-parse", "HEAD") !== target) throw new Error("Update verification failed");
      stage = "restart";
      relaunch();
      done = true;
      return result("Updated Threadcrest. Restarting…");
    } catch {
      // Fixed stage labels aid diagnosis without exposing Git output, paths or credentials.
      return result(`Source update could not be completed (${stage}). Check the network and Git checkout, then retry.`);
    } finally {
      if (stopped && !done) { try { await recoverService(); } catch { /* Service Health can recover */ } }
      if (frozen && !done) { try { await unfreeze(); } catch { /* window may already have closed */ } }
    }
  }
  return () => {
    if (!checking) checking = check().finally(() => { checking = null; });
    return checking;
  };
}
module.exports = {createSourceUpdates, samePath, sameCheckout};
