# FreeHand Rust migration

Baseline: fe10a75e186c4c4c19b236ee928af6920ec041b4.
Goal: Rust runtime and Tauri shell, existing HTML/CSS/JS.
See DECISIONS.md and HANDOFF.md. Active original feature branch unchanged.

| Unit | Status | Evidence |
|---|---|---|
| Offline model metadata, pure logic | Done, switched on in lab | 708 exact + 323 held-out at seed 42828; gate passed |
| Catalog resource opening/cache/lookup (3 Python functions) | Open, retained until storage port | Existing tests pass |
| Git command path batching, pure logic | Done, switched on in lab | 156 exact + 149 held-out; gate passed |
| Git graph record parsing | Done, switched on in lab | 423 exact + 190 held-out; gate passed; all 14 condition outcomes |
| Git graph query validation and snapshot fingerprint | Done, switched on in lab | 542 exact + 298 held-out; gate passed; all 10 conditions |
| Git graph bounded read-only subprocess adapter | Done, switched on in lab | Independent Rust tests + original-vs-native comparisons; no automated arbitrary-process gate |
| Git graph orchestration (refs/tag resolution/shallow boundary) | Native Workbench read-only mode verified | Explicit ordinary .git directory capability; native records/state/process helpers and Python parity, 13 HTTP contracts; linked worktrees and Git writes pending |
| Settings: reasoning effort and saved model IDs | Done, switched on in lab | 357 exact + 174 held-out at seed 42828; gate passed |
| Settings: production profile copying/shape validation | Open | Pure reference functions extracted; kept in Python (size gate on combined unit did not pass) |
| Native offline settings/model/account metadata | Integrated in persistent project mode | Actual Workbench settings and composer routes, frozen profile and synthetic account CRUD; 6 HTTP/SSE contracts and bundled effort parity; no real credentials/provider |
| Atomic settings/session-configuration JSON byte writer | Done, switched on in lab | Independent Rust and integration tests; exact JSON bytes, atomic replace, concurrent writers |
| Session history: transcript format, title and complete journal prefix | Done, switched on in lab | 518 exact + 217 held-out; gate passed; all 28 condition outcomes |
| Runtime host transcript and last-good writes | Done, switched on in lab | Reuses native atomic writer; copied task runtime keeps stdlib fallback |
| Journal user-text presentation | Done, switched on in lab | 128 exact + 97 held-out; 4/4 condition outcomes; Rust Anything gate passed |
| Read-only real-schema session snapshot reader and journal pagination | Native prototype verified | Differential tests against Python, explicit read-only directory capability; 24 randomized rewind fixtures |
| Writable native offline lab: creation, journal append, redo, lock, SSE, revisioned UI drafts | Prototype verified | 3 new Rust recovery/locking tests and 4 subprocess suites; original JSON schema and Python flock/history checks on Linux |
| Native project/session management | Integrated in persistent offline Tauri mode | Explicit project capabilities, add/hide/search/sidebar, named/pinned/archived sessions and reversible trash, per-project Git history; 8 HTTP/SSE contracts and desktop launch test |
| Production live session orchestration, locking and auth store | Open | Native persistent project sessions exist; approved real tools, live provider/account/settings wiring and production cutover pending |
| Responses wire line/completion helpers | Done, switched on in installed host | 187 exact + 62 held-out; 10/10 condition outcomes; copied runtime stays stdlib-only |
| Responses request construction and ordered gateway deployment | Done, gated and used by host/native agent | 758 exact + 152 held-out; 500 prior-commit production-body comparisons; preserves plan stream/cache and tool history |
| Responses HTTP/SSE transport and output digest | Native loopback prototype verified | Fragmented SSE/JSON, terminal/errors/usage, deadlines/cancellation, exact differential fixture tests; writable lab integration |
| Chat and Anthropic production request constructors | Done, gated and used by host/native agent | 1049 exact + 83 held-out; 1000 prior-commit comparisons, 300 independently executed native comparisons; preserves provider rules and Anthropic history |
| Chat Completions and Anthropic Messages HTTP/SSE normalization | Native loopback prototype verified | SDK/Python differential tests, fragmented tool calls, signatures, refusal, cache accounting and JSON; shared bounded transport |
| Unanswered call IDs | Done, switched on in installed host | Rust Anything 188 exact + 34 held-out; original copied runtime fallback |
| Native turn loop and tool-result pairing | Prototype verified | 105 randomized Python repair comparisons; three loopback provider modes, two synthetic tools, interruption/refusal/limits |
| Workbench agent session integration | Prototype verified | Native asynchronous Responses fixture turns, cancellation, durable user/round/intent/result checkpoints, monotonic phase SSE, restart repair without tool replay |
| Bounded process fixture | Native prototype verified | Actual Unix child process/group handling, cleared env/private cwd; explicit opt-in Workbench mode with durable results and abort/restart tests |
| Bash formatting and operator-only native adapter | Prototype verified | Original truncation gate 276 exact + 150 held-out; real isolated operator commands, combined live log, exit/timeout and journal format compared against Python |
| HTTPS provider transport, origin binding and sensitive headers | Native library verified against local test TLS | Explicit HTTPS origin, platform roots, synthetic CA-only test root, no redirects/proxy/key logging; shared response parser, deadlines and cancellation; live account wiring pending |
| Anthropic explicit cache points and trace insertion | Done, gated and used by host/native request builder | 829 exact + 100 held-out; 500 previous-method comparisons; preserves four-point budget and trace bytes |
| Auth routing, API key name, expiry and token metadata | Done, gated and used by host/native planner | 1164 exact + 98 held-out, 1500 prior-method comparisons; native plan keys restricted to official Responses base |
| Native account store and refresh transaction | Verified isolated HTTPS lab and production-shaped routing | Per-account locking, rotation, terminal errors, active-account pinning, symlink/hardlink rejection, no actual credential use |
| OAuth registration-client selection | Done, gated and used by host and native login | 378 exact + 116 held-out; original registration identity retained |
| Browser authorization-code callback, PKCE, exchange and revocation | Verified isolated HTTPS lab | CSPRNG and S256, state/nonce/issuer/audience/expiry checks, local callback host, no cross-origin revocation, lock and account isolation; real provider and production store pending |
| Codex account quota windows and match policy | Done, gated and used by host/native | 1640 exact +170 held-out, 700 prior-loop comparisons; no invented limits |
| Codex account quota RPC and Workbench indicators | Native protocol + synthetic Workbench verified | Exact initialize/account/read/rateLimits/read only, bounded child, session and active-account isolation, explicit stale state, 5h/7d and visible TEST label; approved CLI library tested with independent stand-in, actual live account activation pending |
| Responses WebSocket and safe HTTPS fallback | Native library verified against local TLS | Standard upgrade and frame library, fragmented messages/ping, deadlines, cancellation, same account affinity, sticky fallback only before create, explicit upstream errors; Workbench/production wiring pending |
| Native WebSocket steering and durable session inbox | Native TLS peer and marked session journal verified | Early/live steering, continuation order, usage per response, tool-terminal deferral, write-before-send, restart ambiguity blocks replay; actual isolated Workbench actor and reconciliation verified |
| Workbench TLS agent sessions and composer | Native entrypoint verified under fixture | Durable HTTP ingress, per-session actor, SSE queue change, queue withdraw, deferred tool followups, atomic transcript+ledger redo, cancellation, sticky fallback across turns, preview script; final output projected at round completion, live token streaming and production provider/workspace still open |
| Production runtime, tools, auth, quotas | Open | Bash not exposed to a model; real credential store, real provider login, production quota wiring, attachment file materialization, hooks and general retry orchestration original |
| Standalone native CLI and HTTP/SSE Workbench fixture | Prototype verified | Native history inspection, embedded assets, isolated loopback HTTP/SSE with 8 independent tests |
| Production CLI, HTTP/SSE server, TUI and Workbench | Open | Original entry point remains; only subset exercised in fixture |
| Tauri desktop shell + packaging | Linux executable built; headless startup integration verified | GTK/WebKit dev dependencies in isolated Debian sysroot, actual linked binary and 9 desktop tests + 2 headless executed checks, private profile, default offline composer and TEST quota demo, exact-origin navigation/new-window/permissions restricted; graphical display unavailable, packaging/full production cutover open |
| Standalone app replay, obligations, and lift | Open | No app-wide replay or cutover |

The generated PORT_MAP measures analyzer-recognized units, not complete app coverage. Its progress is NOT the percentage of the entire migration. 41 callable functions use Rust under temporary PyO3 bridges. Python/Electron still run the app and will be removed only at final cutover. Tests cover desktop-independent logic; Windows platform branch was simulated, not run on Windows.

### Checkpoint 29: native Files and user image attachments

`freehand-native/src/files.rs` binds bounded read-only file operations to
explicitly approved project directory capabilities or to the current
session's images directory. `pictures.rs` validates bounded raster payloads
and numbered attachment names; `lab.rs` persists images and history via
the existing redo transaction; `lab_http.rs` exposes authenticated
Workbench listing, search, file preview and download endpoints and a
session-scoped image ticket. Original frontend preview rendering is reused
with mutating/open/reveal controls suppressed. Arbitrary filesystem
access, edits, execution, real provider calls and complete OS sandboxing
remain open. See native README for limits and denied path classes.

### Checkpoint 30: approved synthetic agent workspace

`freehand-native/src/workspace_fixture.rs` adds session-local bounded
read/create/replace/list tools behind a distinct operator-approved lab
mode. Existing `agent_fixture.rs` dispatch/persist hooks and `lab_http.rs`
actual Workbench turn/SSE endpoints carry these tools. `lab.rs` initializes
and revalidates dedicated lab/session scope, records durable tool intent and
reconciles unknown outcomes without replay. `process_fixture.rs` retains
fixed operations only, with existing process supervision. This validates
write/cancel/recovery plumbing in Linux fixtures; live provider/tool policies,
actual arbitrary shell in a genuine execution boundary, project editing,
native CLI/TUI and final production cutover remain open.

### Checkpoint 31: incremental native Workbench response and tool output

`provider.rs`, `transport.rs`, `websocket.rs` expose a bounded live
assistant-text observer only to unauthenticated loopback fixture agents.
`agent_fixture.rs` wires it and the process observer into the real native
agent loop; `process_fixture.rs` incrementally decodes fixed subprocess
stdout/stderr. `lab.rs` retains short ephemeral previews independently
of durable journal sequence, resets them on commit/abort and restores
the current prefix after SSE replay. `lab_http.rs` connects actual session
actors. `app.js` renders inert live text, replaces snapshots, discards
transient text when the authoritative assistant message arrives, and
updates the existing tool card in place. Original history, usage and
provider framing remain unchanged; real provider streaming requires
production routing and a separate credential-safe observation policy.

### Checkpoint 32A: session connection resolution

`freehand-native/src/session_route.rs` resolves legacy flat and named saved
connection metadata with explicit session selection, independent credential
availability and origin approval. It reuses `accounts::Route` and the
gated model list, catalog and effort helpers. `inspect-session-route` is
read-only; `auth-lab-call` selects the same pinned route for actual mock
HTTPS dispatch when passed config-shaped settings and selection. No real
provider launch or credential store has been enabled.

### Checkpoint 32A audit repair

Snapshot scope enforcement in `sessions.rs`; bounded UI draft requests and storage
in `lab_http.rs` and `lab.rs`; same-scope ticket reuse/renewal in `lib.rs` and
`lab_http.rs`; pinned provider controls in `session_route.rs` and `main.rs`.
Mixed revision ordering matches in Python `workbench_state.py`. Native HTTP/TLS
contracts and the Python navigation harness cover the reproduced failures.

### Checkpoint 32B: original storage preflight

`freehand-native/src/legacy_store.rs` is the shared explicit, read-only legacy
config/auth adapter for native CLI and Tauri startup preflight. Both parse the
actual original schema; only account readiness and saved key names feed the
pinned resolver. Home ownership, file modes, bounded no-follow reads and
no implicit ambient data are enforced. The synthetic TLS auth lab also reads
saved config using the same reader and pins the account through refresh.
Production credential acquisition, writes, OAuth, provider dispatch and the
actual production Workbench launch remain gated. No provider expense.

### Checkpoint 32C: immutable credential transaction

`accounts.rs::BoundSession` is a private-state pinned capability produced by
`LegacyStore::bind` (original) or `AuthLab::bind_saved` (marked fixture).
The app-facing config preflight uses its metadata only; the existing
saved-config mock TLS CLI operation goes through its shared transaction.
Original and fixture token validation/refresh transport modes are isolated;
original auth refresh uses the fixed official origin and existing Python
lock/atomic storage schema. `dispatch_live` is an approval-gated library
entrypoint, with no production CLI/Tauri caller yet. Unit tests exercise its
original-mode transaction with test-compiled canned replies only, while the
saved-config contract uses actual local TLS. Production UI/agent wiring,
OAuth sign-in, quotas, permission tools, packaging and GUI parity remain open.
