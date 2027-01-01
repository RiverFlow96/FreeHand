# Session work tracking

This preview builds on Threadcrest's existing local session metadata. It adds a task board and a tracked delegation
command; it does not decide what to do next, automatically run extra agents, or infer progress from generated text.

## Agent-side contract

The local managed runtime adds concise instructions to its system prompt. Existing sessions receive these instructions
when the updated runtime opens them; restart Threadcrest only when the current job has finished. The original standalone
benchmark runtime has no injected note. A task list is useful for multi-step work, not mandatory for a simple question.

### Native Session Tasks

The runtime exposes `update_plan` as a structured model tool. The model publishes a real checklist for multi-step
work and replaces its snapshot as the work advances, with no Bash task commands needed. For example, an initial
call contains:

```json
{"tasks": [
  {"id": "inspect", "title": "Inspect existing code", "status": "completed"},
  {"id": "develop", "title": "Implement and test the feature", "status": "in_progress"},
  {"id": "verify", "title": "Verify acceptance criteria", "status": "pending"}
]}
```

Use the same IDs on later calls, mark completed only after checking the work, or use blocked for a real obstacle.
The native tool can read the current plan with `{}` after resuming or losing context to compaction. It preserves
linked worker task IDs/titles even if the model omits them from a new list. An empty list clears unlinked tasks.
Each session (including a child) has its own durable plan. The current board is independent of conversation rewind:
undoing text does not erase already recorded worker relationships or silently change explicit task statuses.
Only the agent can decide when to call the tool; rendering the plan does not start additional agents, request
status from the provider, force an extra inference, or fabricate progress. Plan changes should be meaningful and
batched with other tools when possible. The existing `tasks` commands remain available for compatibility and
explicit worker progress reports, but are no longer needed to construct the plan.

### Managed delegation

Use the exact delegation command advertised in the harness with a task ID from the current native plan.
For a source installation, the command is the environment's Python executable followed by `-m freehand`,
rather than possibly outdated `freehand` or `codex` binaries on PATH:

```bash
# Commands run INSIDE the active parent's Bash tool.
CLI="$HOME/Programation/Projects/FreeHand-custom/.venv/bin/python"
"$CLI" -m freehand delegate --task-id develop --model MODEL_ID --effort LEVEL --prompt "Implement the feature and test it"
# Inspect the real child result and independently verify the acceptance criteria.
# If something fails, resume the same CHILD_ID rather than starting another worker.
"$CLI" -m freehand delegate --task-id develop --model MODEL_ID --effort LEVEL --resume CHILD_ID \
  --prompt "Correct the missing acceptance criterion and rerun the affected tests"
```

Then update the corresponding native plan task to completed only after verification.

Use the actual model ID and supported reasoning effort selected for that provider. The synchronous delegate command uses
the existing connection and works in the Bash working directory while the parent's runtime lease is held. It refuses
changed connection profiles, mismatched model or effort, non-Standard speed, missing task IDs and duplicate or
concurrent worker launches. The managed command serializes the coordinator's worker launches; a tracked implementation worker cannot
launch nested tracked agents. A task with an existing worker must be resumed by exact child ID, with the original
model/effort and effective account. The original worker remains linked in the sidebar. It does not select another
account or automatically retry with another model. ChatGPT plan sign-in is pinned for the child to the effective authenticated subject before its first request. The command consumes the selected
provider's real quota/credits; the user must authorize delegation and budget. A plan account pinned by delegation
uses explicit ChatGPT sign-in even when the coordinator uses automatic authentication. If an older tracked worker
was saved with an account ID and automatic authentication, resuming its exact ID repairs that local configuration
only after verifying the same account, official Responses endpoint, connection, model and effort. Neither the
coordinator's settings nor global connection defaults are modified. The task storage and UI polling themselves
never call any model. Native plan updates are explicit tool calls; batch them with existing calls to avoid extra turns.

The worker may track its own local subtasks, but does not delegate them. The parent receives a compact JSON session
and result, including measured token counts, elapsed time, exit code and a report path.

### Partner progress and yielding control

A tracked worker can update its own short, explicit progress report from an existing Bash call:

```bash
"$CLI" -m freehand tasks report working "Finished the regression tests"
# Use one of these when a decision or intervention is required:
"$CLI" -m freehand tasks report blocked "The required fixture is missing"
"$CLI" -m freehand tasks report needs_feedback "Which of the two valid behaviours should we choose?"
```

The report is local, bounded to 240 characters, and shown in the coordinator's right drawer. Report meaningful
milestones, not timed model turns. Never include credentials or raw logs. Actual activity timestamps come from local
session metadata and file modification times, not invented model status. A quiet but leased worker is still running;
silence is not evidence of a blocker. A blocked or needs-feedback report ends the managed worker's turn after the
current tool batch, without another worker inference; the compact result contains the explicit status and reason.
The linked coordinator task automatically becomes blocked. The coordinator resolves the issue or asks the user, then resumes the same worker
when authorized. Resume resets the current report to working. A tool that never returns is still subject to the
existing Bash timeout; no new model is started or remote request sent simply to monitor a worker.


- `usage` is cumulative for the child session.
- `run_usage` is the increment for this invocation, including cache and reasoning counters; unknown values are null.
- On a correction, `result_path` points to that correction's report, not the initial session's result.
- These are measured model counters, not percentages of the subscription. Cache is a subset of input, reasoning a
  subset of output, and failures without usage cannot be counted as zero.

The child's complete event log remains accessible through its own session; `delegate --events` explicitly restores
the full event stream for debugging. Long child output is not copied into the parent's context by default. Child
completion is not proof that the parent has validated the work; explicitly mark the parent task completed only after
checking the result. On failure, mark blocked or pending and explain the error rather than silently retrying.

## Quota-efficient review protocol

When using Astra Low as the coordinator and Luna as the implementation worker, choose the actual supported IDs
and the explicitly authorized effort from your configured connection. These roles are a user choice, not hard-coded
routing. Do not use Max automatically; match the task complexity and user-selected effort.

1. **Plan once:** give the worker a bounded scope, acceptance criteria, relevant files and checks. Do not delegate
   simple changes when the delegation overhead exceeds the work.
2. **Implement and validate:** the worker changes code, writes or updates independent tests, and runs the focused
   tests, lint, type checks and relevant build. Return changed files, command exit statuses, a short result and risks.
3. **Verify:** the coordinator reads the actual result and diff, independently reruns the relevant deterministic
   checks when needed, and reviews high-risk changes (authorization, state, data, threading, contracts and integration).
   Escalate missing coverage, failed checks or consequential changes to a deeper review; do not repeat the entire
   implementation or launch a separate review model for every task. A green test suite is not proof of correctness.
4. **Reuse:** resume the same worker for narrowly specified fixes. Between separate tasks, prefer a fresh coordinator
   session with a short handoff if the current context has become large; do not automatically compact or switch models.
5. **Measure:** compare the 5-hour and weekly quota snapshots before and after each run. If either cannot be measured,
   stop further budgeted tests until the user approves. Token counts and cached input are diagnostic; subscription quota
   is not necessarily proportional to token count or estimated API price. Use an identical task and fresh initial state
   for direct-vs-delegated benchmarking. Do not double-count cached input or reasoning tokens.

Local deterministic commands do not call a model themselves. Running CI on GitHub may use Actions minutes, and tools
that themselves call an AI service are not deterministic free checks. Keep the user's explicit budget and approval
requirements; the harness does not automatically start a second model or enforce an unobservable subscription quota.

## Backend contract

- `tasks.json` is an atomic, bounded session-local snapshot. The native tool and compatible CLI updates share
  an independent file lease; no runtime session lock is reacquired from Bash. Native calls are scoped to the running
  local session, validate the entire snapshot before writing, and preserve delegated task IDs and titles. IDs are unique, titles capped at 160 characters, and at most 64 tasks
  can be tracked. Invalid boards are reported rather than silently overwritten.
- `delegate` validates the active parent lease, the model/effort/configuration, and the task ID before starting a
  fresh headless session, or resumes the exact existing child under a separate coordinator lease. The real child's
  session metadata contains the parent's ID, task ID, launch model and effort. Existing ordinary headless launches are still linked when the current runtime observes them.
- The authenticated read-only `GET /api/sessions/{id}/agents` returns direct child relationships and the current
  board (`tasks`: an array, or null if invalid). It does not read transcripts or credentials, create controllers,
  launch models, or give asset tickets access. Child status is based on the runtime lease and durable final state,
  never inferred from text. An interrupted process is not shown as completed.
- The dedicated Tasks button opens the native right-hand drawer, with progress, explicit states, and partner cards.
  Split panes have their own drawer; switching sessions keeps the task drawer open but discards stale responses.
  The left navigation stays unchanged. The user can open a linked child from a task, partner card, or Agents.
  Parent task completion is an explicit independent state, not a synonym for child process completion.

External tools such as `codex exec`, legacy binaries, different session homes, and old sessions launched before
the update cannot be retroactively linked. Instead, use the explicit new command after updating. The feature is for
the Python/Electron preview branch; the independent Rust/Tauri migration does not yet have this contract.

## Verification

```bash
uv run --no-sync pytest -q tests/test_native_plan.py tests/test_taskboard.py tests/test_delegations.py tests/test_web_delegations.py
```

Tests use local fake responses, actual CLI launches, durable task state, API authorization and JS rendering/navigation
without spending provider quota. Browser tests require an installed Chromium binary. The sequential-worker and resume
contracts apply to `delegate`, not generic external commands that can run outside this managed flow.
