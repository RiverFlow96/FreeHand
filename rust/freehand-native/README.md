# Freehand native migration checkpoint

This is an **offline, read-only fixture**, not the replacement for `freehand`.
It runs the existing Workbench HTML/CSS/JS from embedded assets on a random
IPv4 loopback port, with a synthetic conversation and the previously gated
Rust session-history functions. No Python process or libpython is needed by
the resulting native executable. The existing installed Freehand continues
to operate unchanged.

```sh
cargo build --locked --manifest-path rust/freehand-native/Cargo.toml
rust/freehand-native/target/debug/freehand-native --version
printf '%s\n' '{"items":[{"role":"user","content":"Example"}]}' |
  rust/freehand-native/target/debug/freehand-native inspect-history
rust/freehand-native/target/debug/freehand-native web-fixture
```

Open the address printed by the last command on the same machine. Ctrl+C
stops the server. The startup token is private to this process; don't share
the URL. The fixture does not access accounts, real sessions, user files or
providers. The original UI may present unavailable actions; the fixture
answers 501 rather than pretending they work. Drafts are not saved by it.
`inspect-history` accepts UTF-8 JSON on stdin (max 64 MB); it does not
read from the user's session directories.

Implemented: exact static assets, loopback HTTP, Host/Origin and bearer
checks, scoped and expiring tickets, ping, synthetic state/history, empty
model/command lists, and an SSE hello plus heartbeat. Path traversal and
all mutations are rejected. The native process uses Axum/Tokio HTTP rather
than hand-written HTTP parsing.

```sh
cargo test --locked --manifest-path rust/freehand-native/Cargo.toml
cargo clippy --locked --manifest-path rust/freehand-native/Cargo.toml -- -D warnings
python rust/freehand-native/tests/contract.py
```

The independent Python test runner is only test tooling; it starts the
compiled binary with an empty PATH and isolated HOME. The browser frontend
VM regression tests remain separate. Actual model execution, real session
discovery, workspace actions, provider/auth/quota and full production/API
compatibility are still pending. The native Rust CLI isn't installed over
the original CLI.

## Read-only session snapshots (checkpoint 7)

The separate web-sessions command accepts an **explicit copy** of a FreeHand
sessions directory. It never discovers a user's home or default data store.
Keep the copied snapshot private; it may contain conversation text and logs.
There is no live session writer, provider connection, config or credential
reader, and no command execution.

    rust/freehand-native/target/debug/freehand-native web-sessions /path/to/test/sessions

Reads session metadata, message timestamps, transcript titles, user/assistant
journal entries, queued messages, context changes, common tool entries and
their session-local outputs, rewinds, and numbered images. Implements
recent/older and sent-message history cursors on the original on-disk schema.
Archived and pinned sessions, project groups and first-page limits are
supported. Recorded project paths are **labels only** (shown as unavailable);
the reader never probes or opens a workspace path. The metadata list is a
startup snapshot; the reader ignores incomplete trailing JSONL records.
The real settings, models, provider state, live streams, draft writes,
workbench mutations, arbitrary file previews, and some clipped legacy tool
argument restoration are still not implemented. A clipped legacy tool
argument that cannot be represented is explicitly refused, not silently
misrepresented. The fixture and Tauri prototype remain separate.

Session directories, subdirectories and regular files are opened using
directory capabilities and no-follow operations; bytes/entry counts are
bounded and there is no arbitrary path read endpoint. Authenticated
session-specific image and SSE tickets cannot access other sessions or the
host filesystem. Tests use an empty PATH and isolated HOME and assert that
the snapshot was not modified.

    uv sync --locked --extra dev
    RUST_ANYTHING_MODE=old .venv/bin/python rust/freehand-native/tests/session_contract.py

This differential suite checks the native results against the original
Python reader, including seeded multi-turn rewind cases and pagination.

## Writable offline laboratory (checkpoint 8)

The new web-lab command uses a **dedicated empty directory** (or one
previously initialized by this mode). It refuses a nonempty, unmarked
directory and competing lab processes. It is different from both the
read-only web-sessions command and the synthetic web-fixture command.

    rust/freehand-native/target/debug/freehand-native web-lab /path/to/new-native-lab

The server binds only loopback and prints a process-scoped token URL. The
same embedded Workbench frontend can list/create lab sessions and submit
text-only turns over the original API shapes. A deterministic local echo
fixture generates responses, never contacts a provider, and counts zero
model calls. The service writes the original session.json, messages.json,
config.json, transcript.json, log/journal.jsonl and .state metadata and
last-good transcript formats inside the lab. It never writes the normal
Freehand data store. The configuration explicitly identifies the offline
fixture and is not intended to run with real providers.

The native writer holds a lab-wide owner lock and per-session file lock.
On Linux the latter inter-operates with the original Python flock.
An fsynced redo record precedes each turn; append recovery validates the
original journal prefix and hash, writes only the remaining suffix after
a partial append, atomically installs the per-file JSON/last-good data,
then removes the redo. Recovery refuses conflicting external writes.
A corrupted/missing transcript can be repaired from its verified last-good
copy; a valid external edit is refused rather than silently replaced.
Sequence cursors survive a restart, with bounded in-process SSE replay
and a replacement history snapshot when the cursor is stale. The retained
journal allows the original Python history reader to read the lab turns.
Draft UI state is isolated from production workbench.sqlite3; it patches
dictionary keys and ignores same-client stale revisions.

This is a **laboratory prototype**, not a fully migrated runtime: no
actual agent/model requests, live tool execution, file edits, shell,
attachments, conversation steering during a running turn, cancellation,
undo, production draft-return receipts, or real account/quota work.
Linux only was tested. Windows lock compatibility with Python is not
claimed. Browser/Tauri window verification remains blocked by the cloud
environment; only independent CLI/HTTP/SSE tests were run. Crash tests
simulate partial and already-applied redo; no power-loss or filesystem
hardware claims. Explicit lab session mutations are never enabled in the
snapshot or fixture modes. There is no network-retry idempotency key yet.

    cargo test --locked --manifest-path rust/freehand-native/Cargo.toml
    cargo clippy --locked --manifest-path rust/freehand-native/Cargo.toml -- -D warnings
    RUST_ANYTHING_MODE=old .venv/bin/python rust/freehand-native/tests/lab_contract.py

## Responses HTTP/SSE transport (checkpoint 9)

The transport accepts **only** the synthetic offline-fixture model and a
positive port on 127.0.0.1. It sends JSON to /v1/responses; no credentials
are read or transmitted, no system proxy or redirect is followed, and no
arbitrary host can be selected. It accepts both streamed SSE and terminal
JSON responses. It incrementally assembles fragmented UTF-8 lines and
multiline events, retains final output items/usage, replaces repeated
indexed output-item events, and preserves encrypted reasoning plus
structured tool calls in the decoded result. It never executes a tool.
It rejects an interrupted/incomplete transport, nonterminal JSON or
reported failure; status, error code and retry-after are separately
reported. Connect/read, overall, keepalive-only and cancellation limits
are bounded. It does not implement production retries or WebSockets yet.

Two explicit local testing entrypoints:

    printf '%s\n' '{"model":"offline-fixture","input":[],"stream":true}' |
      rust/freehand-native/target/debug/freehand-native provider-fixture 12345 1000 5000 0

(The arguments are local fake server port, idle ms, total ms, optional
cancellation timer in ms; 0 means no timer.)

    rust/freehand-native/target/debug/freehand-native web-lab-provider /path/to/new-lab 12345

The latter uses the writable isolated lab and a local fake provider.
It serializes fixture turns, passes canonical Responses-format history
with store=false and output IDs stripped, validates the completed reply
and commits through the durable journal. Tool calls, refusals and
incomplete responses are not committed or executed. Usage is recorded as
fixture_usage (zero real model_calls). Browser SSE delivers the committed
turn, not live token deltas from the upstream fake stream. The original
web-lab deterministic echo and read-only web-sessions remain available.

    RUST_ANYTHING_MODE=old .venv/bin/python rust/freehand-native/tests/provider_contract.py

The contract tests start ephemeral local servers and compare against
Python's response assembler and digest. No actual provider credentials,
API request or subscription usage. Production Chat Completions,
Anthropic/Copilot, ChatGPT account routes, WebSocket, TLS/real provider
auth, cumulative metering, tool execution and live cancellation UI still
need migration.

## Responses WebSocket transport (checkpoint 23)

`ResponsesConnection` borrows an approved Responses HTTPS transport, credential,
and session UUID. It upgrades a verified TLS connection using the existing client,
then uses RFC6455 frames. A handshake timeout/refusal may fall back to HTTPS, once
per session; 401/429/5xx and redirects remain status errors. After attempting
`response.create`, failures never trigger an automatic replay, even before the
first event. Frames, total response, inactivity, cancellation and HTTP fallback
share bounded budgets; pings do not count as model progress. The returned object
contains the normalized result, transport and fallback message if applicable.

`provider-ws-fixture <idle-ms> <total-ms> <cancel-ms>` accepts a bounded JSON
spec like the existing TLS fixture, with optional `repeat: 1..3` to exercise
session affinity and sticky fallback. Numeric loopback, a dedicated test CA,
offline-fixture model and synthetic bearer only. Run
`python rust/freehand-native/tests/websocket_contract.py` after building.
This is not the live provider/Workbench path: native steering, proxy CONNECT,
session-level retries and durable session integration are still pending.

## Mid-turn steering (checkpoint 24)

The native Responses connection now accepts a bounded steering receiver and
a persist-before-send inbox callback. The caller retains each message's stable ID
and text; only an acknowledged, subsequently started continuation incorporates
it into the result's transcript. The result includes earlier response usage
separately from the terminal response. Terminal tool calls defer any unconsumed
messages, and ambiguous sends never retry or disappear automatically.

The synthetic CLI accepts `steers: [{"id":"a","text":"change","delay_ms":0}]`,
optional `restore`, and an explicitly marked/empty `journal_root` with optional
`journal_session`. This exercises real TLS frames with an independent peer and
the existing laboratory's private, atomic session storage. The actual fixture
journal is durable before send; a nonempty unresolved journal prevents automatic
restart. No actual provider, user workspace or real quota is used.

This is not yet connected to the Workbench composer or agent round loop; the
caller must durably accept input, atomically settle confirmed items with the
transcript, and handle deferred messages at the next safe boundary.

## Workbench TLS agent fixture (checkpoint 25)

`web-lab-ws <marked-or-empty-lab-dir>` accepts a bounded JSON spec on stdin:
`{"base":"https://127.0.0.1:PORT/v1","approved_origin":"https://127.0.0.1:PORT","ca_pem":"..."}`.
No account credential is accepted. The Workbench now calls the existing native
agent loop and ResponsesConnection directly. Durable ingress, queue withdrawal,
cancel, SSE queue receipts, session-scoped sticky fallback and atomic transcript
+ steering settlement are covered by `tests/lab_ws_contract.py`. Ambiguous
steering requires explicit reconciliation; never automatically send it again.

Run the disposable developer preview from desktop-tauri/preview-ws.py (Python
is only the synthetic peer harness, not a runtime dependency). Actual token
streaming before a round completes, production workspaces, general agent tools,
and real provider/account wiring remain open.

## Read-only native Git workspace (checkpoint 26)

`web-lab-git LAB_DIR APPROVED_REPO` binds one explicitly chosen ordinary Git
repository to a separate marked lab and a Git History session. The original
Workbench renders native graph, detail and branch summary endpoints without
mutation controls. Only authenticated, capability-bound reads are allowed;
no Git network access or provider inference. Linked worktrees, external
alternates and redirected/symlinked metadata are rejected. This is not
an independent OS sandbox against concurrent local-user modification.

## Persistent multi-project Workbench (checkpoint 27)

`web-lab-projects LAB_DIR APPROVED_ROOT [APPROVED_ROOT ...]` permits local native
conversation management and safe Git history for explicitly chosen Unix
directories. HTTP cannot approve additional roots. Use Add project to select
one of the approved paths; sidebar add/hide, local sessions, rename/pin/archive,
search, trash/restore and read-only Git work in one Workbench. The private
marked lab is separate from each project. Re-run with the approved roots after
restart. No permanent purge, real provider, project file editing or arbitrary
shell. The project capability is not a general sandbox.

## Native preview settings (checkpoint 28)

In `web-lab-projects`, General and Appearance preferences, model selection,
reasoning effort, synthetic account/connection metadata and saved model lists
persist in the private lab. The catalog is bundled and uses the gated Rust
effort/list helpers. Existing sessions keep snapshots of their selected model,
profile, test account and conversation preferences. Every connection is TEST;
no real provider discovery, API keys, sign-in, quota polling or account
credentials. The engine remains `offline-fixture` and performs no inference.

## Native file previews and picture attachments (checkpoint 29)

In persistent projects mode, the Files Workbench and composer file search
use explicitly approved project roots. List directories, preview bounded
UTF-8 text, CSV/TSV, and raster images, or download individual allowed
files. Session attachments have a separate capability and are persistent
across restart; users may attach or reuse up to four raster images totaling
4 MB per turn. Pictures are journaled with the transcript through an
idempotent redo transaction, and shown in the original conversation UI.
The offline response never sends them to a model.

Reads reject symbolic links, hardlinked and special files, path traversal,
mount-device changes, replaced/revoked project roots and known secret path
patterns. This is not an OS sandbox or a classifier for arbitrary secrets
inside ordinary files. HTML/SVG are inert source, PDF/office files are
download-only, and local open/reveal/edit/move are unavailable in native
preview. No project changes, real provider or live model inference.

## Explicitly approved synthetic workspace tools (checkpoint 30)

`web-lab-workspace DEDICATED_LAB FIXTURE_PORT --operator-approved`
starts the native agent HTTP/SSE Workbench against an explicitly chosen
loopback mock Responses peer. It requires a new/empty lab or a dedicated
workspace-marked lab; it never adopts an existing project or original
FreeHand directory. On Linux each conversation has its own private
`fixture-workspace` directory. The agent can call `fixture_workspace` with
`list`, `read`, `create`, or `replace`; the latter requires the current
SHA-256 from a read. Only flat allowlisted UTF-8 filenames, up to 64 entries
and 64 KiB per file, are accepted. No deletion, traversal, absolute paths,
symlinks, hardlinks, special files, sensitive filenames, other conversations,
or shell scripts. File creation is atomic/no-clobber, replacement validates
the expected revision, and directory identity is checked. Do not use this
mechanism as a general OS sandbox or as concurrency protection against an
independent local process running as the same user.

The unchanged `fixture_process` supplies only fixed subprocess operations
with bounded output, time, cancellation and process-group cleanup. It
never executes generated workspace files. Durable tool intent precedes any
operation; after an ambiguous crash the persisted transcript reports unknown
outcome and does not replay the operation. The fixture tools are not exposed
by the normal offline project preview or the stable app. No real provider
credentials, inference or arbitrary project editing are enabled here.

Run the independent end-to-end test (after `uv sync --locked --extra dev`):
```sh
cargo build --locked --manifest-path rust/freehand-native/Cargo.toml
RUST_ANYTHING_MODE=old .venv/bin/python rust/freehand-native/tests/lab_workspace_contract.py
```

## Incremental native Workbench streaming (checkpoint 31)

The actual HTTP agent fixture, TLS WebSocket agent and its HTTPS fallback
now emit assistant text *during* the upstream response, not only after
completion. The observer consumes normalized public output-text deltas,
never reasoning or tool-call arguments. It is enabled solely for the
unauthenticated numeric-loopback offline fixture, not credential-bearing
provider requests. The fixed subprocess fixture also streams bounded
decoded stdout/stderr while running, including split UTF-8 characters.

`native_preview` and `native_tool_preview` are transient SSE events tied to
the current durable sequence without advancing it. A subscription gets
durable replay (or journal snapshot) first, then the current bounded
preview; reconnect resets and replaces the transient prefix. The client
treats it as inert text until the committed assistant/tool result arrives,
avoiding duplicate history entries. On cancellation, protocol failure or
restart the incomplete assistant preview is discarded; durable tool intent
and completed results remain. These previews are not persisted as model
context. Assistant preview is capped at 128 KiB and the recent tool preview
at 6000 bytes. The installed stable Electron/Python app is unchanged.

## Session connection routing preflight (checkpoint 32A)

`freehand-native inspect-session-route` reads a bounded JSON object from stdin:
`settings` (config.json-shaped, no credentials), `selection` (optional
connection_id, model and reasoning_effort), `availability` (non-secret
account IDs and key variable names only), and `approved_origin` (explicit
HTTPS origin). It resolves a pinned route without reading any account or
environment file, performing I/O to providers, or changing settings.
Active profile flat values override stale active profile copies; inactive
profiles remain independent. Unsupported advanced options and missing
credentials are rejected. This is not a production login command.
`auth-lab-call` accepts the same settings/selection fields in its fixture
spec and verifies the model matches before fetching synthetic credentials.

### Explicit original-configuration preflight (Unix)

`freehand-native inspect-config ABSOLUTE_PRIVATE_HOME APPROVED_HTTPS_ORIGIN [CONNECTION_ID]`
reads only config.json and auth.json in that explicitly selected directory.
It returns the resolved model/account route, never token or key values, and
does not dispatch a model or alter the directory. No default HOME or environment
API keys are consulted. Use an owner-only directory and owner-only auth.json;
original config.json may have ordinary read permissions, but cannot be
group/other writable. Symlink, hardlink, special files and oversized inputs
are refused. Use synthetic copies in tests. For the marked synthetic TLS auth
lab, `saved_config: true` plus `selection` selects config.json rather than inline
config/settings (mutually exclusive). Actual account refresh remains disabled
outside that lab.

The original preflight now binds a private immutable `BoundSession` and returns
only metadata; it never grants live dispatch. Marked `auth-lab-call` with
`saved_config: true` uses the shared bound transaction and dedicated loopback
TLS. The library's original-store live entrypoint requires explicit operator
approval and is not exposed by the native CLI or Tauri yet. It does not allow
a subsequent request to override the endpoint, selected account or model.
Original and synthetic stores/refresh transports are deliberately distinct.

## Checkpoint 33 — pinned connected text actor (opt-in)

The native Workbench can now launch a separate, explicitly approved text-only
ChatGPT Responses session using a saved FreeHand connection on Unix. The
default is still offline. Both commands require **existing, distinct,
owner-only absolute directories** for conversations and original authentication.
Use a fresh conversation directory; it is permanently marked with the selected
provider, model, account, mode, and authentication directory identity. An
offline lab or a different connection cannot adopt its history.

The live entry point is
`web-connected-text STATE AUTH APPROVED_HTTPS_ORIGIN CONNECTION_ID_OR_DASH --operator-approved-live`.
This is a manual operator action: sending text may use the selected ChatGPT
plan quota. Startup does not contact the provider. No project, shell, file
attachment, tool execution, queued turns, automatic login, or account switching
is supported in this mode. The configured model and reasoning settings are
pinned; the HTTP composer cannot override the connection or enable tools. Each
submitted turn permits only one provider response. Tool calls returned despite
the empty tool list are rejected, not executed. Checkpoint 33 initially supported completed-response text only; checkpoint 34 adds streaming and session affinity below.

The independent test entry point `web-bound-fixture STATE AUTH` reads a JSON
specification from stdin with an explicit selection, approved origin,
provider_base/provider_origin, refresh_base/refresh_origin and CA certificate.
It accepts only a marked synthetic account directory and numeric-loopback TLS
peers, and the offline-fixture model. It exercises the identical pinned actor,
durable checkpoints, account refresh and restart without actual credentials or
inference. Production mode cannot use the synthetic store.

Run `python -m unittest bound_agent_contract` with the native binary compiled,
`PYTHONPATH=src:rust/freehand-native/tests`, and the original Python runtime
available to the independent test runner. The suite uses only loopback peers.
No installed application, real account, quota or external project is modified.

## Checkpoint 34 — bound streaming and native terminal

Connected text now streams assistant-text deltas through the same transient
Workbench SSE events as the offline agent. The immutable route owns a
credential-filtered observer: an exact bearer echo is rejected even if split
across deltas; a possible partial prefix stays buffered. Reasoning and tool
arguments never enter the preview. A failed, cancelled, or interrupted turn
clears transient text and does not replay a provider request. Only the final
validated response is committed to history. No new user data is sent on restart.

Each bound conversation has a private durable random UUID, allocated before
its first provider call. It is reused as the original Responses
`prompt_cache_key` and normalized `session_id` header unless the saved global
cache preference is false. Existing bound conversations without this field
upgrade lazily under their session lock. Different conversations use different
UUIDs. The live idle timeout honors the saved bounded preference (default 300
seconds, max 600 seconds) rather than the fixture's three seconds; the hard
live deadline is 40 minutes. There is no automatic resend.

The same bound actor supports a native terminal JSON-lines client:
`freehand-native ask-connected-text STATE AUTH APPROVED_ORIGIN CONNECTION_OR_DASH --operator-approved-live [SESSION_ID]`.
Read a UTF-8 prompt from stdin (max 100 KB); omit SESSION_ID for a fresh
conversation. stdout emits a session ID, incremental preview updates, final
assistant response and terminal outcome. Ctrl+C interrupts the active turn.
Use the session ID to resume explicitly. It is still a text-only opt-in;
sending live text can consume plan quota. No shell/project tools or login
are available. The CLI does not output bearer/ticket URLs or raw terminal
control sequences. This is a native noninteractive text client, not yet
the full interactive TUI.

For local contracts only,
`freehand-native ask-bound-fixture STATE AUTH SPEC_JSON [SESSION_ID]`
performs identical terminal operations against marked synthetic accounts and
loopback TLS. No real account or system configuration is needed.

The bound session state and terminal outcome include cumulative observed
response usage from completed responses: input/output tokens, cached input and
reasoning (subsets, not additions), and count of reported usage records. The
synthetic mode remains unbillable. An interrupted or lost live call may still
consume quota; this counter is not the provider's plan-usage meter or a cost
estimate. Older conversations start counting at the upgrade, not retroactively.

## Checkpoint 35 — explicitly approved development workspace

The connected actor now has a **separate** Linux workspace mode. Text-only
launches remain unchanged and reject all tools. Workspace mode requires the
operator to select an existing, absolute, owner-only root, separate from
conversation storage and authentication. No automatic chmod, workspace
adoption, or startup mutation of the selected project is performed. The
root's device/inode is part of the durable connection binding. A directory
descriptor lock serializes native runtimes; path and mount identities are
checked again for operations. Existing nested visible directories are
supported, but directory creation, deletion, hidden files, symlinks,
hardlinks, mount crossings and unrecognized file types are refused.

Manual opt-in Workbench launch:

    freehand-native web-connected-workspace STATE AUTH ROOT APPROVED_ORIGIN CONNECTION_OR_DASH --operator-approved-live --operator-approved-workspace

For a terminal JSON-lines turn, replace web-connected-workspace with
ask-connected-workspace, optionally append an existing SESSION_ID, and
provide the prompt on stdin. Account/model, root and permissions are fixed
before dispatch. This mode may consume plan quota and may send explicitly
requested permitted file contents to the selected provider. Use a dedicated
private workspace copy if the project contains sensitive material or other
concurrent editors. The selected account's literal access and refresh
credentials are refused in tool inputs/results; blocked credential and
internal filenames are never exposed. This is not a guarantee against other
arbitrary secrets in user-provided source files.

The sole tool workspace_files permits listing a directory, reading a UTF-8
file, creating a new file without clobbering, or replacing a file after a
matching SHA-256 read. Files are bounded to 64 KiB, directories to 512 entries,
and paths to 12 visible relative components. Replacement uses an atomic
exchange and checks the preserved prior entry; concurrent modification
fails or is reported as an unknown outcome with previous data preserved.
Native runtimes cannot share the workspace lock. A local editor that does
not honor the lock can still race; do not edit the same file simultaneously.
Each turn has at most eight provider responses, seven single-tool rounds,
a whole-turn deadline and durable intent/result checkpoints. No tool can
run after the last usable provider round; cancellation or process loss
never repeats an earlier mutation. An operation already underway may
have completed.

Tests use web-bound-workspace-fixture STATE AUTH MARKED_ROOT with synthetic
TLS JSON specification on stdin, or ask-bound-workspace-fixture STATE AUTH
MARKED_ROOT SPEC_JSON [SESSION_ID] with a prompt on stdin. The synthetic root
requires an owner-owned .native-bound-workspace-fixture marker containing
exactly "native synthetic workspace" and one newline; a live launch refuses it.
Neither mode can overlap auth/session directories. A different root cannot
reopen existing bound conversations.

Shell/Bash remains disabled in this mode: the cloud's Bubblewrap probe
failed creating the isolated network namespace's NETLINK_ROUTE socket
(Operation not permitted). No fallback to unsandboxed execution was added,
and no claims about real shell execution or the user's physical Linux are
made. Actual provider/account and plan quota were not exercised.

### Opt-in Codex plan quota (native connected preview)

For an existing **personal** ChatGPT connection and a separately signed-in Codex CLI,
append `--operator-approved-quota ABS_CODEX ABS_CODEX_HOME` after the live/workspace
approval flag(s) of `web-connected-text` or `web-connected-workspace`. Use the actual
executable and a separate, owner-only existing Codex home; no auto-discovery or
account copying occurs. For example, using explicit paths selected by the operator:

```sh
freehand-native web-connected-text /path/to/state /path/to/freehand \
  https://api.openai.com - --operator-approved-live \
  --operator-approved-quota /path/to/codex /path/to/codex-home
```

Substitute `quota-connected` for `web-connected-text` to print one JSON status row
without creating a chat turn. Workbench displays the original circular 5h and
weekly indicators using the same local endpoint. No inference RPC is sent.
The Codex executable must be a trusted executable outside the approved workspace,
auth and state directories. Its private home must be separate from those directories.
An expired or inaccessible Codex sign-in must be repaired by the operator using
the official CLI, not through the quota read.

The driver uses the documented account protocol
([Codex account schema](https://github.com/openai/codex/blob/main/codex-rs/app-server-protocol/src/protocol/v2/account.rs)):
initialize, account/read without a requested refresh, rateLimits/read, then
account/read again. Only the matching personal plan and 300/10080-minute windows
are shown; shared/enterprise workspaces, non-ChatGPT credentials, missing identities,
ambiguous registrations with the same email, changed paths or mismatches show unknown.
Email/plan matching is not proof of equal OAuth registration IDs (not exposed by
this RPC); the UI identifies the source as Codex CLI and limits as account-wide.
Cached snapshots expire after 60 seconds, and no previous success is substituted
after a failed verification. Codex controls its own local account state; FreeHand
never reads its tokens or sends them to a provider. This path is tested with a
synthetic local executable, not real account quota. Native account commands are described below; the separate native graphical account manager is described below.

### Native account registration and selection (Linux preview)

Use an existing owner-only FreeHand home directory selected by you. For a new
installation create a separate private directory (`mkdir -m 700 /absolute/path`).
The existing original `auth.json` schema is supported; no automatic migration
or credential copying occurs.

```sh
freehand-native accounts-native /absolute/private/freehand
freehand-native login-native /absolute/private/freehand --operator-approved-oauth --new-account
freehand-native login-native /absolute/private/freehand --operator-approved-oauth --account SUBJECT
freehand-native select-native /absolute/private/freehand --operator-approved-oauth SUBJECT
freehand-native logout-native /absolute/private/freehand --operator-approved-oauth SUBJECT
```

Choose `SUBJECT` from the metadata-only account listing. Login opens your default
system browser with the documented **Sign in with ChatGPT** authorization flow;
complete the sign-in yourself or press Ctrl+C to cancel. The authorization URL
is not printed. To keep retained ID tokens out of OS process arguments, the
optional returning-account hints are omitted on the native browser flow; the
account selector remains visible, and the returned verified identity must
match the selected account. Login verifies RS256 using the official issuer's
JWKS, issuer/audience/authorized party, expiry, issued-at, nonce and access-token
hash when present. The implementation uses the already-resolved ring crypto
library rather than a handwritten RSA primitive. No token is forwarded on
redirect. The original host identifier and registration ID are retained.
The subject-keyed legacy schema cannot contain two distinct registrations for
one subject; such a second registration is refused without replacing the old one.
A missing or withdrawn ChatGPT plan scope never inherits a previous grant.

Selection changes only the store's active account; already bound sessions and
explicit connection profiles remain pinned. Sign-out attempts revocation of
the specified account only, then clears its local access/refresh/ID tokens,
retaining registration/host metadata. `revoked:false` means the remote
revocation was not confirmed; check ChatGPT Settings if needed.

The live authorization origin is fixed. Tests use an explicitly marked, isolated
signed fixture with generated RSA keys and TLS, not actual provider credentials.
No live sign-in has been attempted in the migration lab. A separate graphical account manager is described below; integration in the existing
connected-session settings is still pending. See
[official sign-in documentation](https://developers.openai.com/siwc/token-sharing-open-source/sign-in)
and [account lifecycle](https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions).

### Graphical account manager

Start the account manager before launching a connected session:

```sh
freehand-native web-account-manager /absolute/private/freehand --operator-approved-oauth
```

Open the local launch address it prints. The manager uses the Workbench
palette and native OAuth flow, with a metadata-only account list, explicit
Continue with ChatGPT/re-authentication, progress and cancellation, an account
selection action and a confirmation dialog for revocation. It is a separate
loopback-only server with an origin-bound per-launch ticket and no agent,
project or model execution endpoints. Only one manager per selected directory
and one account operation at a time are allowed. No startup provider requests,
credential copying, OAuth URLs or provider tokens are sent to the renderer.

Adding an account preserves the current selection when one exists. Use account
changes the next launch's active account only. A previously pinned connection
or open conversation cannot be silently changed. Close the manager and start
the connected preview with the desired saved connection. Real OAuth consent
must be completed by the operator in the system browser. If remote revocation
could not be confirmed, the manager reports that local credentials were cleared
and directs the operator to account status rather than claiming remote success.

Tests use a separate marked signed TLS store and exercise the same endpoints
and state machine. The synthetic callback URL is available only through the
private test fixture handoff, never the renderer. Browser DOM interactions are
tested with an independent Node test harness; physical Linux desktop rendering
and real ChatGPT consent remain unverified in the migration environment.

## Interactive connected terminal (checkpoint 39)

The terminal uses the same pinned native server as the Workbench for every
prompt, rather than starting a server per message. No provider request is
sent until a nonempty non-command line is entered. Choose an explicit private
state/auth directory, connection and approved HTTPS origin:

    freehand-native terminal-connected-text ABS_STATE ABS_AUTH APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-live
    freehand-native terminal-connected-workspace ABS_STATE ABS_AUTH ABS_ROOT APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-live --operator-approved-workspace

Same workspace capability and account binding as the corresponding one-shot
commands; no shell execution, ambient configuration, or automatic sign-in.
Single-line prompts (100,000 UTF-8 bytes), `/help`, `/new` (lazy new session),
`/sessions` (up to 100 visible IDs), `/resume ID`, `/status`, `/quit` and EOF.
Ctrl+C interrupts the active turn, or exits while waiting for input. This is
an append-only terminal, not the original full-screen rich TUI: transient
text that fails to commit is explicitly marked discarded, and a durable
answer supersedes a differing transient preview. Normal streamed replies
are printed once. Tool names/status only; no arguments, output, event
tickets or credentials. Control characters in server data are escaped.
Counters report observed session usage, not quota estimates.

After a failed or disconnected turn the client exits rather than submitting
another prompt or replaying an ambiguous operation. Restart and explicitly
resume after checking the durable conversation. The original JSONL ask
commands share the same per-turn event stream and retain their output shape.

Tests: marked TLS fixtures `terminal-bound-fixture ABS_STATE ABS_AUTH SPEC_FILE`
and `terminal-bound-workspace-fixture ABS_STATE ABS_AUTH ABS_MARKED_ROOT SPEC_FILE`
use the same real terminal loop. No provider requests from slash commands;
multi-turn context, new/resume, streamed answer once, escaped control sequences,
interrupt/continue and workspace tool visibility are covered by independent
process contracts. No real account or quota is used by these tests.

## Restricted native ACP v1 (checkpoints 40, 42)

An external ACP client can start the native agent as a stdio subprocess:

    freehand-native acp-connected-workspace ABS_STATE ABS_AUTH ABS_ROOT APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-live --operator-approved-workspace

The connection uses the existing explicit, immutable bound workspace/account
route. Supply the exact approved absolute root as `cwd` in `session/new`, with
an empty `mcpServers` array. It never adopts a root or credential supplied by
the external client, nor launches client MCP processes.

This preview supports `initialize`, `session/new`, `session/load`, `session/prompt`,
`session/cancel`, and streaming `session/update`. UTF-8 text and resource
links are supported; links are inert text references, not fetched. Session
creation/handshake perform no inference. Up to 64 session IDs per process
and four concurrent prompts in distinct sessions; another prompt in a busy
session is rejected. Model/tool updates are ordered; tool arguments/output
are omitted. Tool calls have unique per-process IDs and terminal statuses.
Matching streamed and durable text is emitted once; uncommitted or
superseded preview text is marked rather than repeated silently. Cancellation
returns `cancelled` after cleanup, with success `end_turn` or bounded error
otherwise. Cancel/EOF affect active turns without repeating a request.
A failed ambiguous session is quarantined from further prompts in that ACP
process. Input is bounded to 1 MiB JSON lines, prompt 100,000 bytes, with
bounded reader/writer queues. Broken output or EOF cancels outstanding work.

Load an existing exact native session ID using `session/load` with the
same approved `cwd` and an empty `mcpServers` array. A quiescent ACP
connection validates the snapshot before replay, sends all saved user and
assistant text and paired tool names/statuses in order, then returns an
empty result. No provider requests, tools, or transcript updates are made
by loading. Private raw arguments/results are omitted, as during live ACP
turns. The bounded native history is checked against the durable provider
transcript and message index (including pre-digest sessions), newer journal
SHA-256, persisted route, affinity and workspace identity. Unknown or
incomplete histories, altered configuration, unresolved ingress and oversized
replays fail closed, not as partial success. Replays are capped at 16 MB and
8,192 updates, with a bounded writer and a 20-second transport deadline.
A second load on the same connection or load while any turn is active is
rejected. The returned historical tool IDs are deterministic within the
session and distinct from newly generated live IDs.

Unsupported features are not advertised: session/list, images, embedded
resources, audio, MCP registration, client filesystem/terminal delegation,
model selection, gateways, authentication flows and custom system prompts.
Use the original Python ACP for those capabilities until migrated. This is
not full protocol parity.

The fixture command `acp-bound-workspace-fixture ABS_STATE ABS_AUTH ABS_MARKED_ROOT SPEC_FILE`
is for independent offline TLS tests only, with the same marked workspace
and marked auth restrictions as the other native fixtures. No real model or
quota is used. Protocol references:
https://agentclientprotocol.com/protocol/v1/initialization,
https://agentclientprotocol.com/protocol/v1/prompt-turn,
https://agentclientprotocol.com/protocol/v1/session-setup.

## Explicit saved API-key connections (checkpoint 41)

The native actor now supports selected saved API-key routes for official
OpenAI Responses, explicitly origin-approved OpenAI-compatible Chat Completions
and Anthropic Messages. These modes are distinct from ChatGPT plan connections
and **may incur provider charges**. They do not make any provider request at
launch, but submitting a prompt may do so. The existing `*-connected-*` plan
commands continue to refuse API-key mode, and API-key commands refuse a plan
connection. No credential is read from ambient environment variables.

Choose a private existing auth/config home, separate private state directory,
exact approved HTTPS origin, and connection name (or `-` for the currently
selected, pinned profile):

    freehand-native web-api-key-text ABS_STATE ABS_AUTH APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-api-key
    freehand-native terminal-api-key-text ABS_STATE ABS_AUTH APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-api-key
    freehand-native ask-api-key-text ABS_STATE ABS_AUTH APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-api-key [SESSION]

Workspace equivalents: `web-api-key-workspace`, `terminal-api-key-workspace`,
`ask-api-key-workspace`, and `acp-api-key-workspace`. Insert ABS_ROOT between
ABS_AUTH and APPROVED_ORIGIN and append `--operator-approved-workspace` after
the API-key approval (optional SESSION only for ask). As before, only the
bounded file operations within that root are available; no arbitrary shell.

The selected credential name, protocol, provider endpoint, model, options,
and directory binding are pinned to the session store. Requests use the
provider-specific builders and verified-origin TLS. Header-only credentials
are withheld from submitted prompt, stored tool/assistant output and
incremental preview including split literal echoes. No retry to a different
provider/account. Durable checkpoint/repair uses each provider's tool-call and
result shape, never repeats uncertain work, and retains each protocol across
restart. Chat and Anthropic usage is normalized using their original wire
semantics; missing input/output usage is not counted as reported. Observed
cached input and cache-write tokens are subsets of input, not additional
totals. Quota rings remain ChatGPT-only; no inferred API cost or quota.

Test-only bound commands use marked fake auth, local TLS and the existing
fixture transport; no paid API or live quota was used in validation. Original
store preflight was exercised with a fake key and a reserved invalid domain,
without submitting a prompt. Advanced gateway controls, other provider
families, switching a live session's provider, MCP, arbitrary Bash, richer ACP
capabilities and installed-app GUI validation remain pending.

## Connected desktop account management (checkpoint 43)

In an explicitly approved live desktop launch, **Connections → Manage accounts
and next connection** (Ctrl+Shift+A) opens a separate local account window on
its own authorized origin and isolated WebView profile. The existing pinned
actor pauses atomically only when idle; creation and prompt dispatch are
refused until the last account-manager operation exits. The manager retains
the actor's exact auth directory descriptor; a replaced directory fails
closed. Sign-in requires the human's explicit button and browser approval.
Default-account selection does not change an explicitly pinned profile.
No HTTP endpoint on the agent server opens the manager.

The new connection planner shows the actual current route, available saved
profiles under the already approved origin and authentication mode, and the
resolved next account/model. Supply a separate existing empty owner-only
state directory. Preparing is read-only: it does not start a provider,
change the default profile, adopt another store, create files or overwrite
conversations. The window produces a safely quoted POSIX launch command
(including the explicit account/profile selection, mode, workspace and quota
approvals and a route fingerprint). The actual Rust startup validates the
fingerprint against the bound route before opening storage or dispatching;
changed profiles fail closed. Close the old desktop app before using the
prepared command. Automatic in-app restart is not yet implemented.

The original standalone account-manager and marked synthetic mode remain
available. No new dependencies or general shell execution were introduced.

## Opt-in isolated Bash (checkpoint 44, target-host verification required)

Linux-only, explicit approval. A current distro-provided, non-setuid,
root-owned `/usr/bin/bwrap` with `--bind-fd`, the namespace restrictions
used below, plus `/usr/bin/bash` and `/usr/bin/prlimit` are required.
The existing safe file-only and text-only modes are unchanged.

Run the standalone benign self-test on the target machine **before**
connecting a provider:

```sh
cargo build --locked --manifest-path rust/freehand-native/Cargo.toml
rust/freehand-native/target/debug/freehand-native sandbox-check --operator-approved-sandbox
```

It prints `"status":"verified"` only if the actual sandbox passed all
gates: new user/PID/mount/network/IPC/UTS/cgroup namespaces, no capabilities
or new privileges, no inherited extra FDs or selected ambient environment,
read-only system runtime, a fresh tmpfs, project-only write, inaccessible
outside canary, background process termination and forced timeout. It
uses a fresh temporary synthetic tree, no provider requests, project or
actual account. Each connected Bash startup repeats the same gate; missing
or unsupported bwrap, denied namespaces, or failed checks refuse startup.
No unsafe fallback or weakened isolation flags.

For a real ChatGPT-connected session after the self-test:

```sh
freehand-native terminal-connected-shell ABS_STATE ABS_AUTH ABS_PROJECT APPROVED_ORIGIN CONNECTION_OR_- \
  --operator-approved-live --operator-approved-workspace --operator-approved-sandbox
```

`web-connected-shell`, `ask-connected-shell` (optional existing exact
session ID), and `acp-connected-shell` are available under the same
approvals. The analogous `*-api-key-shell` commands instead require
`--operator-approved-api-key` (provider may bill). State, auth and
project must be separate private directories, with the native executable
outside the writable project; the shell binding cannot be silently
opened as a different capability. The model gets only the new `bash`
tool: cwd /workspace, 30s default / 120s max, bounded captured text,
no detached work or networking. Durable tool intent/result uses the
existing transaction and interrupted/execution-uncertain results are
not re-executed on resume.

The child is a single-threaded internal exec path, not a web or arbitrary
process launcher: validates exact device/inode/mount and root-owned
tool identity, scans project entries for nested mounts, hardlinks, shared
writable files, special files/sockets and foreign owners, passes only the
approved directory descriptor to Bubblewrap, clears the environment,
binds the root read-write at /workspace, binds distro runtime read-only
and does not mount host auth, state, home, /etc, /run or host /tmp. The
shell uses no profile and limited file/CPU/address space/process/open FD
resources. The startup handshake distinguishes entered sandbox from
unconfirmed execution. No additional crate dependency.

Use a dedicated trusted, private checkout with no secrets, no host
IPC endpoints, no hardlinks to external files, no nested mounts and no
concurrent local-user mutation. Shell can modify and read **all** files
inside the explicitly approved project, including hidden files: do
not approve a private home or a directory with credentials. This is a
local sandbox using the installed kernel and Bubblewrap, not a VM or
total CPU/memory/disk quota; it cannot defend against a hostile local
operator or kernel vulnerability. Network-dependent builds and
persistent background services are intentionally unsupported.

The actual namespace self-test has **not run successfully in the cloud**:
a previous benign namespace probe was denied by that environment.
The local build and deterministic launch/approval/refusal tests do not
establish runtime confinement. The required target-host self-test is a
blocking condition for actual model-controlled execution.
Primary reference: https://github.com/containers/bubblewrap/blob/main/bwrap.xml
and https://github.com/containers/bubblewrap/blob/main/bubblewrap.c .

### Explicit offline history adoption (Linux)

The native runtime does **not** open the installed legacy profile or copy auth,
configuration, project/worktree paths, tool output files, or provider bindings.
For a closed, finalized conversation with visible text, supported completed
historical tools and optionally explicitly approved user PNGs, prepare a private,
detached snapshot by copying only the selected session's `session.json`,
`transcript.json`, `.state/meta.json`, and `log/journal.jsonl`. The snapshot
root must be owner-only, contain the session ID subdirectory, and have a regular
marker file `.threadcrest-detached-snapshot-v1` containing exactly
`detached finalized session snapshot\n` (newline terminated). Do not mark the
original or active profile. The destination must not exist; create its parent
with mode 0700. Use absolute paths:

```sh
freehand-native plan-import-snapshot "$snapshot" "$session_id" "$new_lab"
# Review the counts and digest, then explicitly approve that snapshot:
freehand-native import-snapshot "$snapshot" "$session_id" "$new_lab" "$reviewed_digest" --operator-approved-import
freehand-native web-lab "$new_lab"
```

The review is read-only; adoption verifies the exact snapshot and destination,
writes a staged isolated offline lab, then atomically publishes without
overwriting an existing destination. No model calls occur. A receipt identifies
the new session ID, which is intentionally different from the source ID.
Legacy reasoning items and recognized harness status lines are discarded, not transferred. Message timestamps are normalized to import time, and usage is not carried into
the new lab. User-visible text can itself contain sensitive information; choose
the snapshot carefully. Unsupported roles, context, unapproved or unsupported
attached images, unknown tools, edits, incomplete or divergent journals, and running sessions fail
closed. This is not yet a general history conversion, account migration, or
live-workspace resume; it is safe adoption of a deliberately narrow subset.

#### Adopt several selected sessions together

Use the same detached snapshot marker and store each selected conversation in its
own session-ID directory with the four files above. Give explicit IDs; unselected
directories are not enumerated. Up to 16 sessions, 1,024 total turns,
4,096 historical tool records, 8 MB of visible text and 8 MB of approved source
PNG bytes can be imported in a single private offline lab.

```sh
freehand-native plan-import-sessions "$snapshot" "$new_lab" "$session_id" "$another_session_id"
# Review all counts and the batch digest before approval.
freehand-native import-sessions "$snapshot" "$new_lab" "$reviewed_digest" \
  --operator-approved-import "$session_id" "$another_session_id"
freehand-native web-lab "$new_lab"
```

The selection is order-independent and duplicate IDs are rejected. Any changed,
missing or unsupported selected history invalidates the whole import. No partial
lab is published. The receipt maps each original ID to its new native ID. Both
single and batch adoption now preserve valid explicit conversation titles
(1–200 characters, without edge whitespace or control characters). Archived
and pinned flags, projects, timestamps, configuration, credentials, and usage
remain outside the adoption scope. No provider or model is invoked. Like single
adoption, this is Linux-only and never replaces a stable profile. An installed
native desktop preview can open this same private lab with
`threadcrest-native-preview --lab "$new_lab"` after stopping its loopback
server; do not open the same lab concurrently. The batch digest is distinct
from prior single-session digests; review again after upgrading the importer.

#### Optional unsent text drafts

In the original Workbench, open the selected conversation and choose
**Settings → Health → Export current draft**. Copy that conversation's exported
JSON file to the matching detached snapshot session directory as `draft.json`.
This is optional and applies to single or batch adoption. Do not copy the original
browser profile, settings database or any credential file.

Review includes draft presence and byte count, without emitting its text into
the summary or receipt. An export added, removed or edited after review
invalidates the digest, including an empty export. Imports accept the original
`{text, files, images}` shape only, with both attachment arrays empty. File
and image exports fail closed, as do extra fields, oversized text and
symlinks/hardlinks; the importer never follows an attached path. Up to
128,000 UTF-8 bytes of text per conversation are accepted. Whitespace, newlines
and Unicode are preserved.

On opening the newly adopted offline lab, the text appears as an ordinary
saved composer draft associated with the new session ID. It can be edited or
deleted, and remains separate from the journal/transcript. No draft is submitted,
queued, or sent to a provider during import. Draft text may contain sensitive
information; place only content you chose to migrate in the private snapshot.

#### Completed historical tool records (redacted)

Finalized **Responses-shaped** transcripts with completed Bash invocations
and answered/skipped `request_user_input` calls are now supported. The importer
cross-checks ordered call IDs, arguments, assistant messages and paired results
between the transcript and journal. Bash exit code, timeout state and duration
must match the original runtime's terminal marker. Question results must match
exactly; unresolved questions and incomplete or orphaned pairs are refused.
Unknown, invalid or unsupported tool representations fail closed (including
Chat/Anthropic tool encodings, tool errors without the original completion
record, outputs exceeding the validation bound, and context rewinds).

Only safe metadata survives: tool type, historical completion status, Bash
exit code and duration. **Original arguments, command text, tool output,
question text/answers, call IDs and any path are not copied or displayed.**
No legacy log output files are read. The Workbench shows redacted historical
cards in their original order among visible assistant text. These records
are isolated journal metadata, not provider function calls: they cannot be
replayed. Import leaves real model/command counters at zero and may continue
with deterministic offline replies. The review receipt reports the historical
tool count and confirms raw tool contents are excluded. Review again after
upgrading (new digest domain).

This is not a secret detector for visible conversational messages or drafts:
those explicitly selected texts can contain sensitive material. Review the
snapshot before adoption. The importer does not transfer an actual credential
store, live configuration, tool output archive, project capability, model
reasoning, usage, or provider state.

#### Optional approved historical user PNG attachments

The finalized Responses-style user message may contain embedded
`data:image/png;base64,...` attachments or original `freehand-image:<sha256>`
references. Neither is imported silently. Copy only the chosen session's
exact referenced PNG files into its detached `image-blobs/` directory,
named by their lowercase SHA-256 hashes (no extensions), and create an
explicit `import-images.json` in that session directory:

```json
{"schema": 1, "sha256": ["<64 lowercase hex characters>", "<next approved digest>"]}
```

List the source SHA-256 of each user attachment in historical order, repeating
a digest when an image occurs more than once. For inline attachments, use the
hash of the decoded source PNG (for example, `sha256sum` on its matching old
numbered picture); there is no need to copy an additional blob. For a
`freehand-image:` reference, list its exact hash and copy only the corresponding
`image-blobs/<hash>` file. Do not copy unrelated image directories, browsing
history, project paths, local files, or provider settings. A mismatched,
missing, unlisted, or extra approval, symlink/hardlink, changed source blob,
missing journal image count or non-PNG/remote/file reference fails closed.
The plan includes image counts plus source and stored byte counts; its digest
binds the exact transcript, approved source bytes and list. Review again after
upgrading the importer or changing any approval.

The conservative PNG-only import validates signature, dimensions (maximum
8192 each dimension, 16 million pixels), chunk framing and CRC, mandatory
pixel chunks and exact image end; animation, unknown chunks/profile formats,
SVG, JPEG, GIF and WebP are not imported in this milestone. Known text, EXIF
and modification-time metadata chunks are removed from the stored PNG.
The importer does not decode compressed pixels itself; the browser uses its
raster decoder. No external path or URL is fetched; only an approved hash-named blob can be read. Output has newly numbered,
private per-session PNG names and the original Workbench picture viewer's
authenticated asset endpoint; neither original references nor original file
paths are copied. Limits: four images per turn, 64 per session, 4 MB source
bytes per session and 8 MB per batch. Images already contain potentially
sensitive pixels: inspect chosen images before approving. No provider or
model is invoked; this remains an explicit offline history adoption, not
live resume. Draft attachments and model/tool-generated image history remain
outside the supported subset.
