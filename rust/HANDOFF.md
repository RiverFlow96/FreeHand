# Checkpoint 4 — 2026-12-27

Read MAP.md and DECISIONS.md. Original branch: feat/native-git-graph-quota at the exact baseline. Migration branch: feat/rust-migration, isolated. Checkpoints 1–4 published in remote migration branch, commits 549533e, ac7dc44, 43d258c and a5f0cc2. Main and operational feature branch unchanged.

Build and test in a fresh checkout with Rust 1.101.0, Python 3.12, uv and verified rust-anything 6.4.1:
```bash
uv sync --locked --extra dev
export PATH="$PWD/.venv/bin:$PATH"
rust-anything build rust/modelmetadata-rs
rust-anything build rust/gitpaths-rs
rust-anything build rust/gitgraph-records-rs
rust-anything build rust/gitgraph-state-rs
rust-anything build rust/session-config-rs
rust-anything build rust/session-history-rs
rust-anything build rust/journal-text-rs
rust-anything build rust/provider-wire-rs
rust-anything build rust/tool-pairs-rs
rust-anything build rust/bash-format-rs
rust-anything build rust/responses-request-rs
rust-anything build rust/other-requests-rs
rust-anything build rust/cache-points-rs
rust-anything build rust/auth-policy-rs
rust-anything build rust/oauth-policy-rs
rust-anything build rust/limits-policy-rs
rust-anything build rust/websocket-policy-rs
python rust/session-storage-rs/build_bridge.py
python rust/gitgraph-process-rs/build_bridge.py
rust-anything gate rust/modelmetadata-rs --held-out-seed 42627
rust-anything gate rust/gitpaths-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-records-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-state-rs --held-out-seed 42627
rust-anything gate rust/session-config-rs --held-out-seed 42627
rust-anything gate rust/session-history-rs --held-out-seed 42627
rust-anything gate rust/journal-text-rs --held-out-seed 42627
rust-anything gate rust/provider-wire-rs --held-out-seed 42627
rust-anything gate rust/tool-pairs-rs --held-out-seed 42627
rust-anything gate rust/bash-format-rs --held-out-seed 42627
rust-anything gate rust/responses-request-rs --held-out-seed 42627
rust-anything gate rust/other-requests-rs --held-out-seed 42628
rust-anything gate rust/cache-points-rs --held-out-seed 42629
rust-anything gate rust/auth-policy-rs --held-out-seed 42630
rust-anything gate rust/oauth-policy-rs --held-out-seed 42631
rust-anything gate rust/limits-policy-rs --held-out-seed 42633
rust-anything gate rust/websocket-policy-rs --held-out-seed 42634
cargo test --locked --manifest-path rust/session-storage-rs/Cargo.toml
cargo test --locked --manifest-path rust/gitgraph-process-rs/Cargo.toml
RUST_ANYTHING_MODE=new pytest -q tests/test_model_metadata.py tests/test_model_efforts.py tests/test_snapshots.py tests/test_gitgraph.py tests/test_gitgraph_layout.py tests/test_gitgraph_records.py tests/test_gitgraph_state.py tests/test_gitgraph_process.py
```
Checkpoint 1 regression: 96 passed, 1 skipped; strict `new` prevents accidental Python fallback. Both unit gates passed without waivers. 864 recorded and 481 fresh/boundary/perturbed cases matched. Original Python models baseline 50 passed; original refactored Git adapter baseline 46 passed, 1 skipped. Independently, earlier version of the same Git grouping algorithm matched 250 randomly generated Windows budget simulations. No physical Windows run. No inference API calls, no real credentials. No performance measurement yet.

Known remaining limitations: 18 model metadata condition outcomes were not exercised, including malformed dict keys; preserve Python's URL and Unicode semantics when broadening tests. Snapshot resource handling (bundled, bundled_efforts, lookup) stays in original by explicit keep. Git adapter retains LIMIT and exception class so monkeypatch and platform behavior are preserved; its Rust algorithm handles large integer budgets. Neither PyO3 adapter is part of the intended final app.

Checkpoint 2: Git ref and commit record parsing factored from the existing graph without changing subprocess behavior. Both pure functions now in Rust. Exact gate: 423 recorded + 190 held-out cases, 23/23 original lines and 14/14 condition outcomes. 117 regression tests pass (1 skipped); 21 are graph integration tests, including shallow clones, malformed data/status 409, detached HEAD, merge DAG and Unicode timestamps. Wide integer conversion maintains Python semantics.

Checkpoint 3: 132 regression tests passed and 1 skipped under strict Rust bridge mode. Query validation and snapshot SHA256 fingerprints migrated with exact Python JSON byte semantics (542 recorded + 298 held-out, gate passed, 10/10 original condition outcomes; the final recording includes the temporary bridge lines in its line counter). A standalone Rust subprocess module uses Tokio, tempfile and a temporary optional PyO3 bridge. Actual git read/error differential tests and Rust process contract tests passed, including 4 MiB output overflow, a shortened timeout, optional failures and fixed environment security flags. Process I/O was manually ported and independently tested, not represented as a Rust Anything unit gate because arbitrary generated process execution is unsuitable. Linux only. An actual repository whose directory contains a non-UTF-8 byte was also validated; both the original filesystem byte path and the SHA-256 JSON fingerprint preserve surrogate escapes. The Python graph orchestration and shallow boundary file read remain.

Checkpoint 4: 217 core regression tests passed, 1 skipped, 2 browser tests deselected. Exact reasoning effort selection and model ID list validation migrated with Rust Anything (357 recorded + 173 held-out, gate passed). Extracted profile shape validation and profile copying into a pure reference module but explicitly kept both in Python after the broader 4-function port matched 655 cases yet failed the size gate. Native atomic bytes writer (standalone Rust with optional PyO3) preserves the original JSON serialization and settings lock, passes independent test fixtures and sets private 0600 Unix file permissions. No runtime auth or transcript persistence changed. Linux only; two real Chromium tests failed at baseline before migration because Chromium exited before providing its DevTools port; excluded through --suite core for this wave. No claim that browser UI tests ran.

Checkpoint 5: Rust Anything history gate passed 518/518 recorded and 217 held-out cases (32/32 source lines and 28/28 condition outcomes). Existing wrapped and bare transcripts and legacy Unicode titles remain compatible. Forks copy only complete journal records; native atomic persistence is reused for host transcript and last-known-good bytes. The copied task-container runtime remains stdlib-only and retains its original writer. 275 core regression tests passed, 1 skipped, 2 browser tests deselected (including 11 focused regression tests), including the isolated runtime fallback. Session orchestration, provider requests, quota/auth storage, and locking are still Python.

Checkpoint 6: added standalone `freehand-native` CLI and read-only Workbench fixture. Existing gated Rust history code links directly; the binary runs with empty PATH and has no libpython dependency according to Linux ldd. Axum/Tokio serve the original embedded frontend with loopback/Host/Origin checks, bearer, expiring path-scoped tickets, ping, synthetic state/history and SSE hello/heartbeat. All mutations and unmigrated APIs fail closed with explicit errors. Eight independent contract tests (6 subprocess HTTP/CLI suites + 2 Rust units), including asset byte equality, auth, scope/expiry/cap, shutdown and isolation, passed. 17 existing JavaScript session-switching VM tests passed after adding the missing splitSession variable to their fixture (16 failures reproduced with unchanged baseline files). 30 backend regression tests passed alongside the VM run; no application frontend changes. Clippy passed strict warnings. No real provider or user storage used. Added `desktop-tauri` with separate app identity and no capabilities; starts the native server in-process. Its Cargo metadata and source API signatures verified, but actual Tauri check is blocked by GLib/GIO and other Linux development libraries absent from the lab. Local Chromium binary is missing; cloud browser cannot reach the local fixture port. No visual/browser or real Tauri execution claimed. This checkpoint is not a functional production replacement.

Checkpoint 7: native web-sessions <explicit-snapshot> opens a copy of FreeHand's genuine directory schema without reading a default home, settings, credentials or providers. Cap-std/cap-fs-ext confine file opens and refuse symlinks; hard limits bound each read. Lists visible/pinned/archived/projects, preserves metadata titles/timestamps, supports full/recent/older/sent history and scoped numbered image routes, replays tool entries, context changes, interrupted answers, legacy clipped assistant replies and rewinds. Project paths are labels (shown unavailable), not followed; directory listing metadata is captured at startup. Legacy clipped tool arguments are explicitly unsupported; live state, arbitrary previews, draft/session writes, provider execution and workspace actions remain unmigrated. Tauri still starts the synthetic fixture. Extracted original export.user_text helper: Rust Anything gate passed 128/128 + 97 held-out; 4/4 lines and 4/4 condition outcomes; native executable uses the same gated function. 142 Python regressions passed (1 skipped) with strict new bridge. Native 2 Rust tests + 6 previous HTTP/CLI tests + 6 new differential suites passed, including 24 seeded 70-step rewind fixtures, 45-turn history paging, legacy response restoration, malformed journal tail, image ticket isolation, and no snapshot or home changes. Clippy passed strict warnings. No physical browser/Tauri tests or real credentials/inference. No claim of complete API compatibility or standalone cutover.

Checkpoint 8: native web-lab <dedicated-empty-directory> creates and writes original-schema sessions and serves text-only messages through the original HTTP/SSE envelope with a deterministic local echo, zero model calls. Explicit marker and lab-owner lock prevent using an arbitrary existing directory. Directory-capability, private temp writes, per-session POSIX-compatible flock, durable redo before journal append, suffix/hash verification, fsynced JSON/last-good and post-restart monotonic SSE sequence/replay. Recovery rolls a partial commit forward without duplicate turns; conflicting journals and valid external edits fail closed. UI state uses isolated atomic JSON with same-client revision and per-dictionary-key merge, not production workbench.sqlite3. Linux tests: 5 total Rust unit tests including simulated partial/already-applied redo, last-good/fail-closed and competing owner; 4 new native CLI/HTTP/SSE suites incl. 12 concurrent turns, actual child-process restart, Python flock collision, original Python journal/history/title match and state revision; 12 prior contract suites; 142 strict-bridge regressions (1 skipped). 163 tests passed, clippy strict warnings passed. No real model/credential, tools, shell, attachments, live cancellation/steering or production settings. Testing in sandbox only; Tauri still synthetic fixture, GUI dependencies remain unavailable. OS-level power loss and Windows interoperability not verified. Reuses gated history text and prefix logic, no new pure-unit gate necessary in this I/O/protocol wave.

Checkpoint 9: extracted original SSE field and Responses completion predicates, Rust Anything gate 187/187 + 62 held-out, 13/13 lines and 10/10 condition outcomes. Installed host uses Rust (strict test verifies); copied task-runtime guard leaves the Python stdlib-only reference intact. Reqwest (no default TLS/proxy/redirect) native local fixture transport uses explicit 127.0.0.1:port only and model offline-fixture. Handles segmented SSE, multiline, UTF-8, stable indexed done events, completion status and exact normalized output/usage, text/reasoning/tool-call digest, plain JSON, status and retry-after, stream errors/interrupt, bounded bytes/deadlines/keepalive-only and cancel. Independent differential suites compare against original Python read_stream and Responses.digest. Optional web-lab-provider sends canonical Responses history to a local fake listener, strips IDs/unsigned reasoning, commits completed text-only replies via the prior durable writer, retains fixture usage with zero real model calls, refuses tool requests and failed/incomplete/refused turns. Browser SSE sends committed output, not live upstream deltas. New provider command and seven subprocess contract suites passed; prior lab/read-only/fixture contract suites are unchanged and re-run. Strict Python regression: 193 passed. Baseline Claude test initially failed due missing socksio in lab proxy-enabled httpx2, reproduced in old mode; installed socksio only in isolated test venv and reran all 193, no repository dependency change. Clippy and 5 Rust tests passed. No real credentials, model calls, auth, TLS, WebSocket, production retries or Chat Completions/other providers port claimed; Tauri graphical build remains blocked.

Checkpoint 10: implemented Chat Completions and Anthropic Messages normalization and digest on the existing bounded native HTTP/SSE fixture. Chat preserves text/reasoning events, ordered indexed tool calls, fragmented function names/arguments and shallow vendor-field merges, reasoning detail fragments, cache write/read/input/output/reasoning counts and reported USD cost; JSON fallback and length/refusal status are normalized. Anthropic assembles indexed text/thinking/signature/tool/citation/compaction blocks, cumulative usage (null optional totals preserve prior values), stop details and refusal; requires message_stop and all blocks closed, intentionally rejects malformed finalized tool JSON rather than accepting partial SDK repair. Tool argument JSON serialization is compared semantically, not byte-identically. Unknown content deltas fail closed. No tool execution. Added provider-chat-fixture and provider-anthropic-fixture CLI modes, all endpoints fixed loopback with offline-fixture model and no auth, shared timeouts, cancellation, redirect refusal and gated SSE line helper. Both native assemblers were manually ported with independent differential contracts against original Chat.read_stream/from_json/digest and the installed Anthropic SDK stream + original relay/usage/digest, not additional Rust Anything callable gates. 229 strict Python regression tests + 5 Rust units + 31 native contract tests = 265 passed (including 4 new Chat and 4 new Anthropic tests; reran Anthropic after fixing signature replacement and null cumulative usage). Clippy passed. No production network, provider auth, request conversion, live lab connection for Chat/Anthropic, WebSockets, actual tools or inference. No desktop GUI validation.

Checkpoint 11: extracted unanswered call IDs as a validated pure module and ported with Rust Anything, exact 188/188 recorded + 34 held-out, 8/8 lines and 12/12 outcomes. Initial gate failed on invalid top-level argument error wording; fixed by defining and testing explicit list validation, then passed without waivers. Three original provider adapters use the gated helper for string/null IDs (preserve original behavior for malformed legacy IDs), copied runtime uses Python fallback. Native repair-fixture command reproduces all three provider pair_calls placements, including duplicate IDs in damaged history; 105 deterministic randomized differential transcripts against the original Python providers. Native agent-fixture <responses|chat|anthropic> <port> <rounds> <cancel-ms> accepts explicit text/history JSON and executes only bounded synthetic fixture_echo and fixture_add in memory; never starts a shell or reads files. Builds provider-specific native tool/result messages, joins Anthropic parallel result blocks on wire, recovers abandoned calls without re-execution, detects ambiguous duplicate IDs before any batch execution, retries up to three empty replies, enforces round/call/input limits, ends on refusal without keeping rejected content or retrying, and relays transport errors/cancellation. Incomplete calls are explicitly paired without executing (more conservative than original for some provider formats). Returns synthetic usage per call and zero model/billing/bash counts. Tested via fake loopback endpoints and Python pairing; does not yet persist multiple agent steps or integrate live lab UI. 231 Python strict host regressions, 5 Rust tests, 37 native subprocess contracts (6 new), 273 total; clippy strict warnings. No real account, actual tool processes, production auth/transport, or GUI.

Checkpoint 12: added web-lab-agent <dedicated-directory> <explicit-loopback-port>, native Responses agent behind the original Workbench HTTP/SSE. POST message immediately starts background execution; per-session active map, OS lock held until final commit, busy/interrupt endpoints with bearer+JSON checks, distinct session turns can coexist. Whole turn is staged in memory by design while tools are synthetic and side-effect-free. Only terminal outcome commits original-schema transcript, message index, ordered assistant/tool call/result journal, fixture-only usage and counters atomically with redo/last-good; refused output is discarded, cancellation retains complete prior rounds, malformed/external edits fail closed with a reconnect notice. The persisted native_event_seq advances with actual committed event count, interoperates with older 4-event turns, and enables snapshot fallback on stale reconnect/restart. Synthetic tool journal records render in native history without opening output paths; original Python history ignores these intentionally nonstandard tool names, while user/assistant text and provider tool pairing agree. SSE delivers committed events, not live upstream deltas. Native contract: actual HTTP tool turns/reconnect/restart, interrupt plus competing session lock, killed process before redo (uncommitted turn discarded without automatic replay), conflicting external edit preserved, refusal after completed tool. Rust recovery test simulates partial redo append and duplicate application with exact monotonic cursor, including old simple turns. 235 strict Python core regressions, 24 browser cases deselected; 6 Rust unit tests + 42 native contract tests, 283 passed total; clippy strict warnings. No real shell/action/model/auth, no browser GUI run, no per-round durable commit (necessary before real side effects).

Checkpoint 13: changed web-lab-agent to durably commit the user message before returning started, each accepted provider round/usage before any tool, a matching tool intent before invocation, and its result before any next tool/request. Reuses existing redo, fsync, original transcript schema, active session lock and event cursor. Phase validation rejects changes to committed history, round with unresolved previous calls, duplicate/answered/mismatched intent and mismatched result. SSE publishes complete committed phase events during multi-round execution, not live token deltas. Startup first recovers redo then safely closes an interrupted active turn: already committed results retained; an intent lacking a result is explicitly an unknown outcome, subsequent unstarted calls are marked not run, all paired with error results and no automatic model or tool replay. Reconnect gets cursor/snapshot without duplicated history. On conflict with external edit, fail closed, retain previously committed checkpoints and do not overwrite that edit. Tests include wrong-result rejection (no cursor change), simulated crash with outstanding intent and unstarted second call, restart idempotence, real child-process kill while second provider round is pending, cancellation while results already durable, tool history/SSE/usage and old partial redo tests. 235 strict Python core tests (24 browser cases deselected), 7 Rust units, 42 native subprocess contracts: 284 passed. Clippy strict warnings; shared existing gated call-ID reconciliation, no additional pure-function gate in this I/O phase. Workbench loop still synthetic Responses only; CLI supports all three adapters. No real shell/model/credential/desktop GUI.

Checkpoint 14: native process-fixture <empty-directory> <cancel-ms> and opt-in web-lab-process <dedicated-lab-directory> <port> run an actual closed child binary using literal arguments only (echo, inspect, sleep, fanout, burst, exit). No external executable/path, shell command, or model-supplied cwd; validate schema and bound time (10 s), combined captured output (128 KB), literal arguments and child sleep/output sizes. Uses fresh private tempfile cwd with cleared env and only HOME/TMPDIR/PATH/LANG; no credentials. Unix process group, bounded wait, asynchronous stdout/stderr collection, cancellation/timeout/output-overflow kill and reap, RAII kill on future drop; Linux fixed child and grandchild install parent-death signal and check expected parent PID. Fanout writes only a fixed private receipt for independent PID observation. On hard host kill disposable tempdir may remain; never cleanup unrelated paths. Not an OS sandbox nor a general shell executor, non-Unix group runner unsupported. Native Workbench process mode adds fixture_process to previous tool allowlist (old modes unchanged), durable intent before start, bounded result JSON/exit/status and both streams recorded before next provider request; nonzero/timeout/cancel results are failures, ambiguity conservatively marked unknown. Tests real subprocess literal output/cleared env/nonzero exit, cap/timeout/cancel, descendant cleanup and independent Linux PID liveness after host kill, disallowed arbitrary paths and nonempty root untouched, Workbench durable process result and cancellation. 235 strict Python core tests (24 browser cases deselected), 7 Rust units, 48 native subprocess contracts (6 new), 290 passed total; clippy strict warnings. No real provider, actual account, arbitrary shell or GUI; Tauri lockfile updated only.

Checkpoint 15: cloud workspace reset; restored exact published commit, Rust 1.101.0 and Rust Anything 6.4.1 from verified release checksums, rebuilt all nine existing bridges and two manual adapters, all nine prior gates re-passed. Extracted original truncate_middle; gate exact 276/276 recorded + 150 held-out, 11/11 lines and all 8 condition outcomes; first attempt missed three wide Python integers, fixed with explicit integer-domain handling and re-recorded without waivers. Host uses gated Rust, copied runtime remains stdlib-only. Factored shared raw byte capture lifecycle; added operator-only bash-fixture <empty-directory> <cancel-ms> --operator-approved. Actual /bin/bash command from direct operator stdin only, not exposed to model/Workbench or fake provider. Dedicated work/log/outputs dirs, no inherited credentials, explicit minimal PATH/HOME/TMPDIR, combined streams and live private log with original $ command prefix, exit code/timeout/cancel, original character and 4 MB byte-omission formatting, returns original-shaped tool_result record. Cap lab execution at 10 s and raw capture at 8 MB; kill process group when limits hit. Shell runs without user/login profiles in this mode, unlike original bash -lc; arbitrary manually approved commands are NOT OS-sandboxed, process group cannot contain deliberately detached descendants, Bash env/Windows/keepalive/hooks/full original production journal integration remain pending. Tests compare fixed benign commands directly with Python tool_bash (stdout/stderr order, invalid UTF8, Unicode truncation, nonzero/zero exit, timeout, invalid args, 4.1 MB output; adjusted only elapsed timing and genuine differing absolute log path lengths), workdir/clean env/no opt-in rejection/cancel, live log readable while running. 281 strict Python tests, 1 skipped and 24 browser cases deselected; 7 Rust tests, 54 native contracts (6 new, last shared runner/process and Bash tests rerun after live-log change), 342 passed total. Clippy strict warnings. No real provider/model calls, personal credentials, arbitrary fake-selected shell, or GUI.

Checkpoint 16: restored the exact last published tree after another workspace reset and rebuilt the toolchain, all host bridges and native binary. Extracted production Responses.body request assembly into a pure JSON helper, plus ordered gateway deployment resolution shared by all providers. Rust Anything exact gate passed 758/758 recorded, 152 held-out; 51/51 lines and 62/62 condition outcomes (the gate leaves four explicit error paths without separately proven reach despite recorded errors). First two gates matched behavior but failed the panic audit; removed unchecked unwraps, no waivers. The installed host uses Rust, and copied task runtime still has a stdlib Python reference. 500 seeded prior-commit production-body comparisons, including JSON key order, matched; 120 native executable comparisons against the Python reference, plus three independent CLI tests including invalid-input rejection and forced-plan streaming. Native Responses turn loop reuses the production request shaper; no credentials, live inference, or account access. Preserves encrypted reasoning only when sendable; strips only original ID classes, filters persistent timing messages, retains tool result IDs, handles persistent compaction, parallel tools, cache key, service tier, summary and plan max-token exclusion. Gateway account routes are ordered validated prefix/account strings; nonstandard old Python account values stay with the existing fallback. Host materialization of local images, UUID affinity headers, transport/credential selection and real provider authentication remain Python. Native CLI accepts normalized spec (not raw settings) and does not open network. Chat/Anthropic production body construction remains open. 430 strict Python core tests passed, 1 skipped; 7 native Rust unit tests plus 57 subprocess contract suites (494 tests total, separate from generated gates and 500 comparisons); warnings-free clippy. The original Tauri GUI has not been built/run. No real personal sessions, model tokens or physical desktop touched.

Checkpoint 17: restored verified stage-16 tree after workspace reset; rebuilt Rust 1.101.0, Rust Anything 6.4.1, all existing host bridges and native executable. Moved the original Chat production request builder and Anthropic history/final params into a pure unit; legacy helper entry points delegate to the retained Python reference rather than duplicate the rules. Three Rust exports are activated under the installed host; the copied container runtime keeps the stdlib reference. Chat includes the provider-specific reasoning field rules, interleaved reasoning preservation/fill, Mistral ID collisions and tool-response gap repair, text/tool-result and nested image URL/base64 part normalization, OpenRouter Anthropic cache marker placement, tool schema wrapping, max-token key selection and request-extra precedence. Anthropic filters unsigned/empty thinking, joins consecutive tool results, chooses old vs adaptive Claude limits, system role placement, eager tool-input streaming, top-level ephemeral cache and parallel tool choice; local image materialization remains between history and body stages in Python. The native agent uses the same builders in all three synthetic protocols, and network-free JSON-stdin build-chat-request / build-anthropic-request commands construct production-shaped payloads with ordered gateway accounts. Native inputs must already have normalized routing and materialized images; real URL parsing/transport/auth/SDK cache-point insertion and authenticated quota are not cut over. Native request errors close the fixture turn rather than panic. Rust Anything exact gate 1049/1049 recorded plus 83 boundary held-out, all 291 source lines and 365/370 condition outcomes; 5 outcomes, 4 error-path reach checks and data-shaped canary remain unproven (no scalar canary answers). Initial diff exposed implicit null insertion by mutable indexing; corrected, re-recorded extra edge cases and passed with no accepted differences. 1000 seeded direct comparisons with last-published actual provider methods matched including JSON key order; 300 fresh native CLI comparisons against Python plus invalid-shape rejection. Both independent matrices are outside the Rust Anything case count. Native clippy strict warnings passed, 7 Rust unit tests and 59 native subprocess tests. Final Python strict core results: 508 passed, 1 skipped (574 total with native tests). No credentials, model calls, real personal data, frontend/Tauri GUI build or installed-app replacement.

Checkpoint 18: workspace persisted and HEAD tree matched the last published stage. Shared the actual HTTP/SSE response read lifecycle between previous unauthenticated HTTP fixtures and a reusable production-capable HTTPS library. Explicit trusted origin must match normalized HTTPS base; rejects credentials in URI, query/fragment supplied by caller, cross-origin/incorrect port, and backslash-newline confusion. Fixed protocol paths match the original Python Responses/Chat endpoints and the Anthropic beta SDK's /v1/messages?beta=true. Uses reqwest Rustls TLS >=1.2 with platform trust roots for the production-capable constructor; separate numeric IPv4 loopback-only constructor accepts dedicated ephemeral test CA roots only, never disables hostname or chain checks, never connects externally. Direct no environment proxy, no automatic redirects or retries or TLS key logs. Caller-held bearer or Anthropic key must match protocol; sensitive header values, credential string and intermediate bearer string zeroized on drop (not a guarantee of wiping all transport copies). Original User-Agent freehand/<running version>, content type, canonical UUID session_id/x-session-id affinity, Anthropic version. Rejects credential in request body, suppresses literal/decoded JSON credential echo in response/error; not a guarantee for malicious endpoints or indirect encoding. Native CLI provider-tls-fixture only accepts offline-fixture model and synthetic fixture-prefixed credential; no default credential access or live provider action. 11 independently controlled local TLS subprocess tests cover actual TLS/SSE for all three providers, plain JSON, generated CA/hostname failures, verified framing/truncation, cancel/timeout, redirect refusal, retry-after, auth type/body/origin restrictions and literal credential-echo rejection. Compared same local HTTPS endpoint with original Python _post and exact meaningful headers, request body, response and SSE observed events; no real inference. Initial two tests used improper HTTP/1.0 body framing over TLS and correctly failed; added explicit Content-Length instead of weakening TLS. Two native unit tests verify approved origin/path, protocol header and UUID rules. Prior unencrypted fixture contract remained unchanged.

Extracted original Anthropic cache point selection and non-mutating marking for trace/replay, exact Rust Anything gate 829/829 +100 boundary held-out, 43/43 source lines and 60/60 outcomes, no scalar canary because return values are structured. 500 seeded previous-commit selection/marking comparisons incl JSON field order. Installed host uses the gated unit through providers and calltrace, copied task runtime keeps stdlib; native build-anthropic-request accepts optional request_ends for final marked wire messages with same maximum four breakpoints. Signed 64-bit ends/indices and arrays of objects are validated at boundary (actual indices from transcript lengths); malformed/out-of-domain inputs fail explicitly. Native HTTPS still not installed in Python host or GUI/real account route; HTTP/2, explicit approved proxy support, Azure/Vertex-specific auth, WebSocket steering, retry orchestration, live stream delivery and authenticated quota remain open. TLS tests used ephemeral certificates in isolated temporary directories; no certs/keys/credentials added to repo. Strict clippy passed. 557 strict Python core tests passed, 1 skipped; 9 Rust unit tests and 71 native subprocess contract tests (637 total, separate from generated parity gates and 500 prior-method comparisons).

Checkpoint 19: existing workspace persisted; last published tree verified. Five pure auth decisions migrated using Rust Anything: normalized plan-sign selection, provider API key variable name, refresh/reuse/login decision with five-minute expiry margin and same-token check across a lock, terminal error classification and updated scope/expiry metadata. Gate exact 1164/1164, 98 boundary held-out, 60/60 lines, 84/84 condition outcomes, 32 altered-answer canaries detected; two explicit error-path reach checks remain unproven. 1500 seeded previous-commit direct Python comparisons matched (600 plan, 600 key and 300 token metadata incl field order). No secrets in recorded inputs. Host adapts metadata only, reads selected key/login status only through original short-circuit; copied runtime retains stdlib reference. Preserves original Python compatibility including its unpinned explicit ChatGPT-mode choice. Native Route independently refuses ANY ChatGPT credential on non-official base, wrong protocol or gateway, including legacy unpinned explicit mode; no account fallback or rotation to bypass quota. Native explicitly named/default key only from appropriate base/supplied availability metadata, accepts explicit no-auth, refuses missing explicit API key, unsupported Google/Vertex and Copilot rather than silently misrouting. Profile input is trusted normalized config plus separately approved origin; actual saved settings UI remains Python.

Native AuthLab explicitly initializes an empty owner-only marked directory, exclusive initialization lock, original auth.json shape, owner-only private atomic fsynced replacement via directory capability, no symlink/hardlink account file or lock, bounded reads; contains only synthetic fixture-prefixed token/client IDs and API keys, does not read the user's default store or actual env credentials. RefreshClient uses dedicated test-CA real TLS on numeric loopback with exact fixed OAuth form and approved origin; no redirects/retry/any live auth server. Account subject pinned before acquiring original-compatible flock; after lock re-read only selected account and skip duplicate refresh when another process rotated a fresh token; temporary errors or invalid token response preserve records, known terminal error clears only selected token set, missing plan scope saves rotation but prevents model call. Scope/expiry updated atomically; unknown/network/cancel ambiguity never retries automatically. Entire synthetic auth-lab-call uses shared HTTPS transport to a second independently controlled loopback fixture; no credential printed, sensitive headers only, explicit fixture model. Route metadata emitted without secrets. 15 native auth subprocess tests: separate cached accounts, rotation, competing forced refresh, Python flock/default active switch while waiting, canceled refresh, terminal/temporary/malformed/scope-withdrawn errors, strict routes, named API key selection, existing-dir/symlink/hardlink refusal and atomic concurrent init, original Python HTTPS refresh form/headers and rotated metadata parity, redirect refusal. Actual starting OAuth authorization/PKCE/browser callback, refresh to official provider, real auth store access, account/profile CRUD UI, quota retrieval, revoked-token logout and production transport activation remain open. Core 645 strict Python tests passed, 1 skipped, 2 browser tests deselected; 9 Rust unit and 86 native subprocess tests (740 total, separate from generated gates and 1500 previous-method comparisons; native auth focused suite and clippy rerun after hardlink check). No actual tokens, login, inference or local user data used.

Checkpoint 20: cloud workspace was recreated; cloned the exact remote checkpoint tree and rebuilt Rust 1.101.0/rust-anything 6.4.1 from verified distribution hashes. Extracted registration-client choice from the original Python login: Rust Anything exact gate 378/378 +116 fresh/boundary/perturbed inputs, 9/9 source lines, 10/10 condition outcomes, all 8 changed-answer canaries detected. Five hundred seeded comparisons with the previous Python registration branch and strict copied-runtime fallback coverage. Installed Python host calls the gated function; the native login calls the identical Rust port. Kept Python's existing error messages and original runtime fallback.

Native AuthLab authorization uses secure random verifier/state/nonce and S256, persistent owner-only host ID, numeric IPv4 loopback callback (requested port or ephemeral fallback), original registration/login query and code-exchange form; URL displayed only to the explicit CLI operator/test driver, no real browser or provider call. Callback binds the expected Host, exact path, state in constant time, rejects duplicate parameters, non-fixture code and cancellation; single consumption. ID token delivered by independently approved TLS loopback replica is checked for issuer, audience, expiry, nonce, subject, and multi-audience authorized party. The fake JWT is explicitly fixture-prefixed; no production JWT verification or real OAuth claim is made. New and reauth clients are selected by gated policy, subject pinned, explicit reauth cannot change registration/subject; exchange/save serialize under the account-store lock after the browser response and reject concurrently modified records. New account preserves other accounts and API keys and can keep active unchanged. Token metadata and atomic private save share the previous refresh implementation. OAuth HTTP uses dedicated test root, no redirects, no automatic retries, bounded response, cancellation/deadline and no userinfo/query/fragment on credential endpoint. Logout uses same-origin OpenID discovery and revocation endpoint, reports revocation confirmation separately from local removal; local clear after an unconfirmed attempt is explicit logout semantics. It never forwards a refresh token to another origin or reports a failed revocation as success. User credentials and provider never touched. Native auth-lab-login and auth-lab-revoke are explicitly synthetic CLI paths, not production sign-in.

15 added native OAuth contract tests in actual local TLS and HTTP: PKCE challenge independently derived with Python, correct original query/form/host IDs, callback wrong state/duplicate/host/path, invalid issuer/audience/nonce/expiry/sub/authorized-party, reauth mismatch, concurrent update before exchange, duplicate registration, missing client ID, declined/cancelled login, port fallback, token endpoint redirect refusal, selected revocation and unconfirmed/cross-origin revocation. Native strict clippy, 9 Rust tests and 101 native subprocess tests passed. 648 strict Python core tests passed, 1 skipped, 2 browser tests deselected (758 total distinct regression tests, separate from parity gates and 500 comparisons). No physical UI/Wayland, real auth, account quota or provider traffic. No cutover claim.

Checkpoint 21: migrated original `limits._codex_windows` and normalized email-match decision into a pure Rust Anything unit, called from Python host and native. Initial correct replay did not meet the size heuristic (130 lines); removed redundant non-wire representation handling and reused the generated numeric helper. Final exact gate 1640/1640, 170 held-out (47 fresh, 73 boundary, 50 perturbed), 24/24 source lines, 30/30 condition outcomes, 8 changed-answer canaries; 72 Rust lines vs 26 Python (2.8x), no waiver. Independent 700 seeded previous-loop comparisons incl NaN/Infinity, integer precision and window order. Wire domain has JSON string keys. Host uses original Python Unicode casefold; native conservatively refuses unverified non-ASCII address equivalence instead of risking showing another account's limits. Native ingress only accepts actual numeric JSON fields (never bridge marker-shaped objects masquerading as numbers); rejects unsuitable time/duration representations for frontend.

Original source reports limits via installed Codex CLI app-server, not an HTTPS generation API. Native quota driver therefore implements the exact four control messages: initialize, initialized, account/read refreshToken=true, account/rateLimits/read; no thread/turn/model methods. One bounded subprocess, incremental line and total response caps, ignores unrelated notifications/invalid lines, suppresses raw upstream errors and identities, deadline/cancellation, process group and child cleanup. Explicit approved executable function exists for production wiring and was tested using an independently scripted local shell stand-in, not real Codex; production code path does not guess remaining quota or send a model call. Explicit `web-lab-quota <session-lab> <auth-fixture> <timeout-ms>` uses the marked synthetic AuthLab and only the native binary's isolated fake app-server child; stdin JSON fixture controls response. No real credentials, quota read, provider, authentication, or model inference occurred.

Native Workbench /api/workbench/limits now returns exact envelope and existing real sidebar code renders percent remaining and time windows. Server projects fixture service and account for overview/history/idle SSE, optionally stores a selected fixture account in session config and refuses conflicting explicit requests; default active account and selected identity rechecked before and after serialized polling, including cached hits; cache key includes registration/time and readiness. No stale quota from mismatched/signed-out peer; temporary failures keep only last verified same-account values with original check time and stale flag. Account mismatch/unknown or missing limits never fabricated. Label TEST is visible on synthetic sidebar, and hover explicitly identifies synthetic numbers; production unchanged except clearing cached values on invalidated 404/409/auth response. Original split-pane owns one shared sidebar; 5 Node VM scenarios cover labels, actual 5h/7d ring arithmetic, stale, mismatch race, conflict clearing and split no duplicate query. These were DOM stubs, not a live WebKit visual test.

13 native quota HTTP/subprocess tests pass, including normalized values matching Python, incorrect account, pinned sessions and default switch mid-read, invalid/missing limits, fallback rateLimits payload, explicit signed_out and error, stale caching, response bounds (stall/oversize/EOF/init error), bearer/Origin/ticket scope and identity secrecy. Separate production-shaped driver unit test uses only a fake local executable. Strict clippy, 10 Rust unit tests, full 114 native subprocess tests, 677 strict Python core tests (including 17 session-switching VM cases), 1 skipped, 2 browser deselected; 5 additional quota-sidebar VM scenarios (806 total distinct regression cases, separate from gate and 700 comparisons). Actual quota retrieval and settings/account CRUD integration in production app remain pending. No real Tauri desktop build yet.

Checkpoint 22: first actual Tauri desktop executable built successfully in the isolated cloud lab. The preexisting Debian runtime already contains GTK/WebKit; development metadata was missing. Created an isolated APT state, copied the distribution's signed snapshot sources, used apt-get update and --download-only with a private status/cache/lists, then extracted packages with dpkg-deb -x to a workspace sysroot (no global install, no laptop changes). Verified pkg-config GTK 3.24.49, GLib 2.84.4, WebKitGTK 2.54.3, JavaScriptCoreGTK 2.54.3 and libsoup 3.6.5. Set PKG_CONFIG_SYSROOT_DIR to the extracted root and PKG_CONFIG_LIBDIR to its usr/lib/x86_64-linux-gnu/pkgconfig:usr/share/pkgconfig (both absolute under root). Rust 1.101.0, Tauri 2.13.1 / Wry 0.58.2; Cargo check, build with CARGO_PROFILE_DEV_DEBUG=0 and CARGO_BUILD_JOBS=2, and strict Clippy --all-targets passed. Actual x86-64 ELF dynamically links the existing system GTK/WebKit and has no missing libraries or libpython. The no-display path now returns an explicit error before GTK initialization rather than panicking.

Desktop app has a separate identifier and preview title. Default is a private temporary writable deterministic session lab; --lab persists only in a new/private marked directory, rejecting symlinks and shared permissions; --snapshot is explicit read-only; --read-only is the sample; --agent-fixture runs against an explicitly provided loopback synthetic peer; --quota-fixture uses explicit marked account fixture plus bounded JSON file; --demo-quota automatically creates a disposable synthetic account/5h/7d sample marked TEST, no real quota or provider. Both session temp and WebView profile are created with 0700 on Unix. The native server lives in app managed state, signals shutdown on actual exit; window navigation limited to exact origin with no userinfo, denies new windows and WebView permissions, no exposed IPC or remote capabilities. Self-child quota peer is dispatched before GUI initialization so the same compiled desktop binary can execute the synthetic quota protocol. --headless-check is restricted to temporary modes; real HTTP verifies composer/session or TEST quota end to end, without display. --smoke-exit-ms requires real page load at the expected origin and root path. New verify-preview.sh builds/tests, checks both headless modes, smoke-loads the real window when a display exists, and can require a window instead of declaring a skip a pass.

9 added Rust desktop tests (launch flags, headless safety, private mode, native HTTP composer, persisted/reopened session, quota-mode state), strict all-target Clippy, two actual executable headless checks also run in env -i with PATH empty and private HOME/TMPDIR: both passed, no entries created in the isolated home, no temporary session/profile entries after exit. 806 prior regression checks were not all rerun (desktop-only change). Real Xvfb attempted using an isolated authenticated display, no TCP; the platform denied Unix-domain socket bind even in the permitted escalation trial, so no GTK display or graphical rendering observed. No screenshot, real Wayland, real login, production quota, provider, companion model, user project or replacement of existing app. User can build/test on EndeavourOS using desktop-tauri/README.md and the smoke command. Do not conflate the executable preview with full migration.

Next: the runnable preview is now available. Prioritize real provider WebSocket/HTTPS fallback and retry orchestration, including original timeout warning and strict no duplicate turn/tool replay behavior. Port original transport decision/pure retry helpers using Rust Anything and verify native actual local TLS/WebSocket mocks. Then integrate native production session/auth/project/Workbench routes and real approved Bash/tool capabilities; expose explicit secure production mode only after coherent application parity. Keep preview and original production app isolated, and do not access real creds or use actual provider inference until user authorizes such testing. When possible use a real display for visual validation (lab display sockets currently blocked; do not evade the restriction). For future build reuse, the sysroot and target tree are in the lab if persisted. If reset, create private APT paths for Dir::State::status/lists, Dir::Cache::archives, Dir::Etc::sourcelist/sourceparts, APT::Sandbox::User; use signed distribution snapshot sources, download-only install libgtk-3-dev libwebkit2gtk-4.1-dev libglib2.0-dev librsvg2-dev, dpkg-deb -x each package into sysroot, pkg-config environment above. Cargo metadata/build do not need Electron.

Rollback for temporary bridges: `RUST_ANYTHING_MODE=old`; the independent working feature branch remains available.

Checkpoint 23: native Responses WebSocket connection over the already origin-bound reqwest HTTPS client. Use its verified TLS HTTP/1.1 upgrade and maintained tokio-tungstenite 0.29 framing (no second TLS stack), validate 101/Upgrade/Connection/accept, disallow unsolicited extensions/subprotocol, bound frame/message and aggregate response bytes/events, do not follow redirects, reuse the SSE event decoder, preserve session affinity and prompt cache body. The per-session connection capability borrows a single authorized transport/credential and session ID, disables WS after a refused/failed handshake and performs HTTPS fallback only before response.create is sent, with the remaining total deadline. 401/429/5xx and redirects are explicit HTTP status failures (bounded machine-readable error code, Retry-After), never silently retried or sent to a redirected destination. After send begins the outcome is ambiguous even before the first event: no implicit fallback/retry; partial tools are not returned; reply inactivity (not ping/pong) and total deadlines enforced, cancel stops promptly. This deliberately favors avoiding duplicate execution over replaying ambiguous requests. The original pure upgrade decision extracted to websocket_policy.py, Rust Anything 35 exact + 23 held-out, 8/8 branch outcomes and changed-answer canary, gate passed; copied runtime stays stdlib-only. Strict Python regression tests 296 passed, 1 skipped plus 6 fault tests; 10 Rust unit tests, 14 independent TLS WebSocket contract cases, 7 HTTP and 11 TLS contract cases (344 distinct checks, excluding gate; prior app-wide tests not rerun). Tauri Cargo.lock refreshed and cargo check passed with previous isolated sysroot. The native CLI provider-ws-fixture takes bounded synthetic request JSON via stdin and only a numeric local TLS endpoint, explicit test CA and fixture credential, no actual provider or inference. Existing Python steering, HTTP CONNECT proxy and high-level retry/backoff remain in reference; native WebSocket has no mid-turn steer or durable Workbench integration yet. No production cutover.

Next: implement full native WebSocket mid-turn steering semantics (early/pending/accepted, continuation ordering, tool-call terminal behavior, per-response usage, durable inbox without replay on ambiguity), explicit safe retry policy and integrate transport through native session/Workbench (not just fixture CLI), with independent peer/HTTP tests. Then complete production-grade approved workspace/Git/agent tools, settings/session/account UI and real application launch parity; preserve isolated fixture mode and prohibit unapproved credentials/inference. Use actual user Wayland environment only with permission. The managed lab has no usable graphical display. Keep both stable branches untouched.

Checkpoint 24: native Responses steering over the same verified TLS connection. SteeringInbox tracks stable ID/text with queued, sending, accepted, incorporated and deferred states, strictly bounded in count/bytes. Persist callback is invoked before writing response.steer; single outstanding steer per response prevents ambiguous FIFO acknowledgements; additional messages stay queued until continuation/next round. ResponsesConnection.call_steered accepts a caller inbox + bounded mpsc receiver and checkpoint callback (Send). It validates response IDs, correlates acknowledgements to current response, rejects duplicate ACK/response IDs and unsolicited continuations, uses shared SSE grammar, interleaves confirmed user messages only after response terminal and subsequent response.created, retains final usage and returns prior per-response usage separately. Tool-call terminal explicitly defers accepted-but-not-incorporated/queued messages; refused messages also stay deferred. After possible delivery, disconnect/cancellation/persist failures remain ambiguous, no replays or HTTPS fallback. Native lab stores validated append-only transition snapshots in the marked session's .state/native-steering.json using its existing atomic private file writer and exclusive session lease; a restart with any nonempty unresolved inbox refuses a new agent turn until reconciled. No automatic copying of the journal into a prompt. The independent TLS peer verified that the actual session journal already said sending when the steer arrived, even before a forced disconnect; a subsequent process reopening that same marked lab refused to start another provider request and preserved the message. Fixture CLI supports bounded steers, delayed arrival, test-only simulated persistence failure, restore and explicitly marked journal_root/session. No real credentials or inference, no arbitrary project files.

25 native WS/TLS peer tests (14 earlier plus 11 new cases), 14 Rust core unit tests, 96 strict original Python steering/transport/retry/Workbench tests; 4 lab contract, 5 lab agent contract, 6 agent contract, 7 HTTP contract, 11 TLS contract, 13 quota contract tests; 9 Tauri desktop unit and 2 actual headless executable checks. 192 distinct passed checks. One pre-existing quota-account-switch race test reported error rather than account_mismatch during concurrent Tauri compilation, then all 13 quota tests passed in sequential rerun; did not change quota logic. Strict native and Tauri all-target Clippy passed, rebuilt actual Tauri executable; no graphical display test. Earlier 344-stage tests not all repeated. Existing Rust Anything bridge remains unchanged; steering's stateful asynchronous I/O manually ported and independently tested rather than represented as a generated pure-function gate.

Next priority (avoid extra detached demos): wire native ResponsesConnection and session steering inbox to the existing Rust agent loop and Workbench composer, through an explicitly isolated TLS fixture mode first. Add durable ingress separate from transport ledger so a message accepted by HTTP survives completion races; publish SSE queue/steering receipts and keep composer drafts. Integrate the complete normalized response/digest and prior usage into the agent checkpoint, settle incorporated entries atomically with transcript/journal; for deferred messages, append only after complete tool results or normal next-turn boundary. On crash, do not silently replay any unresolved sending/accepted/incorporated intent. Verify actual Workbench endpoint through local test TLS, split session cancellation, restart and tool duplicate prevention. Then prioritize production workspace, approved tool/permissions, session/account/settings routes, git graph and real app parity (before real account calls, user authorization). Proxy and higher-level retry policy still pending. Preserve main and stable feature branch.

Checkpoint 25: application integration, not a detached wire-only demo. The existing agent loop now dispatches to ResponsesConnection through an explicit native TLS fixture configuration (numeric loopback and dedicated CA, no credential, fixed offline-fixture model and only deterministic echo/add tools). web-lab-ws starts the native Workbench HTTP/SSE server with the same shipped frontend and actual /api/sessions/{id}/message, /interrupt, /unqueue endpoints. Per-session actor and channel, independent simultaneous sessions. HTTP queue/steer ingress is committed in session meta and journal before acknowledgement; the same serialized redo transaction commits normalized transcript and confirmed user items, records prior response usage, settles the transport ledger, and removes only corresponding ingress IDs. Deferred steer after tool terminal is appended only after all tool results commit. Queue mode starts a new turn after a successfully replied turn; late ingress persists even if actor/mailbox closes. Unsent queue can be withdrawn; an active or ambiguous steer cannot be taken back as if unsent. Errors/cancellation or a crashed ambiguous delivery stop automatic work and preserve pending state. Existing fixture modes cannot overwrite a session with unresolved steering. SSE queue_changed and user receipts use stable queue IDs and actual frontend queue state. Sticky fallback recorded per synthetic session; corrected the HTTP fallback envelope so normal digest/response works instead of nested data. No real provider, credentials or user projects.

Native/Tauri startup supports --ws-fixture DIR SPEC_JSON; developer-only desktop-tauri/preview-ws.py creates disposable TLS CA and simulated peer (stdlib Python+OpenSSL; NOT runtime dependency), launches compiled Tauri with local temp lab and TEST service name, and --self-test exercised real native composer against the same fake server. User can execute from the migration branch: cargo build --locked --manifest-path desktop-tauri/Cargo.toml ; GDK_BACKEND=wayland python3 desktop-tauri/preview-ws.py. Press Enter on one message, then Enter for a steer or Ctrl+Enter for a queue while the simulated response is running; use "herramienta" to see the synthetic echo tool; no subscription consumption. Preview uses distinct isolated directories and app identifier. New mode compiled, Linux cloud graphical display still not available. Existing Tauri headless checks only default offline and TEST quota; user physical GUI result not yet confirmed.

Verification: 9 independent Workbench HTTP/TLS tests (live steering+queue+SSE, tool followup ordering/exactly once, sticky HTTPS, crash+cancel ambiguity, durable unsent queue withdrawal after restart, two simultaneous sessions, bearer/origin rejection), developer preview self-test, 25 WS wire cases, 4 lab/5 lab-agent/6 agent/7 HTTP/11 TLS/13 quota contract cases, 14 Rust unit tests, 61 focused original Python tests (59 deselected), 9 desktop unit and 2 actual executable headless checks: 167 distinct checks. Native/Tauri strict Clippy, final binary rebuild; earlier stages' other tests not rerun. During development caught nested HTTP fallback and missing interrupt route; fixed before final assertions. Original Python bridge code unchanged. No real token use or production cutover.

Next priority: native production-capable workspace + Git graph HTTP Workbench integration using approved directory capabilities (strict scope/read-only Git at first, validated refs/graphs/snapshots; no real user repo modifications). Port original Git graph orchestration and route using existing Rust graph record/state/process units and independent local Git fixtures, preserve current preview. Then move to production settings/auth/session creation/project selection, approved editing/tool permission enforcement, live token/event streaming, attachment handling, proxy and safe request retry policy, operational Tauri shell. Do not keep building disconnected wire demos. For production launch, explicitly separate approved real workspace/account mode from fixture, never use real models/credentials without authorization. Keep main and existing functional branch unchanged until user approves cutover.

Checkpoint 26: native Workbench Git history with an explicitly approved repository directory. Rust now orchestrates HEAD, refs (including nested annotated tags), shallow boundaries, all/current scope, topo ordering, bounded history, snapshots, and commit details using existing Rust Anything records/state/process units. No Git write routes or model calls. Fixed command allowlist, local configuration checks, metadata and output bounds, no hooks, external diff, textconv, lazy fetch or network protocols, and per-session binding. The separate marked lab cannot overlap the approved repository. Symbolic refs are omitted as in the original graph. Stale snapshots are rejected. Ordinary .git directories only: linked worktrees, external alternates, redirects, metadata symlinks and unsupported configurations are deliberately refused. This is not an OS sandbox against concurrent same-user changes. Header and original Git pane expose read-only history without mutation controls. No live account, project write, or provider enabled.

Verification: 13 actual native HTTP Git contracts including original Python graph parity for merges/refs/shallow/detached/unborn/SHA-256, 1000 cap, changed snapshot, immutable repository digest, external-helper rejection and restricted workspace header. 36 focused original Python Git regression tests, 3 Rust process unit tests, 14 native unit tests, 4 existing lab and 9 Workbench TLS HTTP contract tests, 9 Tauri launcher tests and 2 executable headless checks. Native strict Clippy and JS syntax checks. Actual graphical interaction on Hyprland remains a manual user check. Keep stable branches unchanged. Next: native project and session management and settings/account wiring using explicit capabilities; implement approved real workspace tools and permission gating, live output and attachment handling before cutover.

Checkpoint 27: persistent native project/session Workbench mode, now also integrates the read-only Git graph from checkpoint 26 across multiple approved project directories. Launch accepts one private marked or empty lab directory and 1–64 explicitly approved canonical Unix directory paths. Root identity binds to canonical path, device and inode; sessions persist the identity, restart requires explicit roots again, replaced/revoked roots cannot be used for new work in old sessions. HTTP never resolves an arbitrary project input; it matches the approved registry. The project folders themselves are not changed. Only original safe read-only Git operations are enabled; no .git metadata redirects, linked worktrees, alternates, network, arbitrary files or commands. Root replacement checking is not an OS sandbox against concurrent same-user races.

Actual Workbench native endpoints now implement project add/remove from sidebar (hide, not deletion), project selection, scoped session creation, persistent title/pin/archive/unarchive, sidebar paging, archived lists, search in user/assistant text, reversible trash and restore (no permanent purge). Fixed sidebar response shape/pin order/duplicate basename handling compared directly against Python Hub.projects with identical recorded sessions and settings. Unicode lowercasing is used for search; full Python casefold parity and complete project configuration/production settings remain open. Metadata edits reserve durable SSE sequence before publishing the atomic metadata file; on interrupted reserve/write, reconnect snapshots rather than reusing a cursor. Trash is a directory rename inside the isolated lab with no overwrite, session locks, directory sync and restored history/sequence. User may switch projects without creating a session to view their Git graph; loose sessions and projects without Git have no graph. Frontend uses actual approved-project picker, original sidebar and Git pane; native preview hides permanent-delete operation. No live account, real inference, arbitrary project file access, shell or project instruction loading. Native synthetic text replies stay clearly offline.

Verified 8 native project HTTP/SSE contracts including real two-repository history, root replacement/revocation, hidden/reopened project parity, pin/archive/search/rename event order across restart, trash restoration, auth/origin/path validation and project digest invariance; 13 earlier Git, 4 lab and 9 Workbench TLS regressions, 14 native unit tests, 5 focused original Python server regressions (77 deselected), 11 desktop tests (including real multi-project launch), 2 actual executable headless checks. 66 distinct checks, strict native/Tauri Clippy, final locked builds and JS syntax. Runtime reuses existing Rust Anything gated history/record/state/process helpers, Rust Anything 6.4.1 verified; no claim of a new pure-function gate or full migration. Graphical Wayland check still only possible on user desktop. Next: production-shaped native settings and model/account CRUD without accessing live credentials, then approved file/tool/permission and live streaming before provider cutover.

Checkpoint 28: native settings, bundled model selection, reasoning effort, and synthetic account/connection CRUD integrated into the same persistent desktop project mode. Native `/api/settings`, `/api/models`, `/api/sessions/{id}/models`, `/config`, Workbench connections/connection/connection-models/test-accounts implement actual composer and Settings interactions. Theme/thinking display/notification and conversation progress/next-question preferences validate against the original allowed values; session preferences and selections are snapshotted at creation, writable while idle, persisted atomically. Original Web UI appearance/General controls and model picker work from this metadata; the offline Models page uses explicitly labeled synthetic profiles/accounts with no key/sign-in/endpoint fields. Inactive profiles and unbound accounts can be removed after confirmation, default profile removal or referenced account removal refused. Renaming an account updates future profile metadata but never mutates existing sessions. The underlying engine's provider/model remain `offline-fixture` even when the UI is configured to display another model; budget, credentials, real account identities and provider calls remain unavailable, and persistent effort is not offered. This is not production sign-in, model discovery or notification delivery; defaults affect preview metadata and UI only. Unsupported settings tabs and permanent actions remain disabled. No real secrets accepted, no credential files read.

Reused Rust Anything gated `session-config-rs` model list and fit_effort, `modelmetadata-rs` efforts with the bundled catalog (static metadata only, unknown IDs use original fallback levels). Re-ran both gates seed 42828: session-config 357/357 + 174 held-out, modelmetadata 708/708 + 323 held-out, all 16 changed-answer canaries detected. Both passed; unexercised condition outcomes remain explicitly recorded. Updated native and Tauri Cargo.lock for those dependencies. Native settings test verifies the complete bundled OpenAI/Anthropic effort lists against original Python and model-list normalization. All selection/config writes remain under session locks with durable SSE sequence, and an observed parallel lock-release flake was fixed using an explicitly unlocked owning guard, validated in five additional parallel repetitions.

Verification: 6 native settings HTTP/SSE contracts (including account deletion/reference isolation, profile lifetime, model selection, restored preferences, key/endpoint rejection and engine remaining offline), 8 project, 13 Git, 4 lab, 9 TLS regressions, 14 native unit tests, 98 focused original Python tests (connections, saved models, effort/catalog), 12 desktop tests and 2 executable headless checks, 1 Node DOM-stub settings UI contract: 167 distinct checks; gate comparisons separate. Strict Clippy and locked native/Tauri builds, JS syntax and clean diff. A real headless Chromium run was attempted but the installed launcher points to a missing Chromium executable (exit 127), so no native WebKit or headless Chromium visual interaction is claimed. No user account, project code or model provider touched. Next priority: approved project file browsing/read and attachment preview within explicit capabilities, then actual permission-aware native tool execution, incremental live provider output and real authentication/config wiring before cutover.

Checkpoint 29: native project Files Workbench, scoped search, file previews/downloads and user raster attachments in persistent projects mode. Approved project capabilities use directory handles and validate project identity. Refuse traversal, symlinks, hardlinks, special files, cross-device mounts, known secret paths, and revoked/replaced roots; no generic home access. Directory listing/search and text/CSV/TSV/raster payloads are bounded. HTML/SVG render only as inert source; PDF/office are download-only. Session images are separate and ticket-scoped. At most four raster images, totaling 4 MB, per turn; attachments are validated, numbered and committed with transcript and journal through durable redo. Recovery of a partially materialized attachment batch is idempotent. Original frontend file search, preview and picture rendering reused, native mutating and OS open/reveal controls suppressed. No project write, network/model request or arbitrary shell. Filesystem checks are not a general OS sandbox or content secret classifier.

Verification: 15 Rust unit tests, 45 independent native HTTP/WS contracts (5 Files, 6 Settings, 8 Projects, 13 Git, 4 Lab, 9 WS), 9 original Python server regressions, 13 Tauri tests, 2 actual executable headless checks, 1 JS settings UI check: 85 passed. Rust Anything session-history and journal-text gates: 646 recorded and 340 new cases match; 24 changed-answer canary checks. Native and Tauri all-target strict Clippy, JavaScript syntax checks, both Cargo.lock files synchronized, actual desktop binary built using --locked. Graphical Wayland window test pending (no display in lab). Temporary fixture remains separate from stable user data, accounts and credentials.

Next: native permission-aware workspace changes and tool execution (isolated test roots only), with precise approval boundaries, output/timeout/cancellation and durable checkpoint parity; then streaming and remaining production auth/provider, CLI, Workbench and packaging/replay obligations. Do not infer complete migration or run a real model without permission.

Checkpoint 30: actual native Web Workbench agent, explicit `web-lab-workspace LAB MOCK_PORT --operator-approved`. A new or separately marked synthetic lab is required; a private per-session directory is never imported from a real project. The provider tool schema and dispatch are augmented only in this mode, with list/read/create/replace of flat allowlisted UTF-8 files, caps 64 files / 64 KiB, directory identity binding, no-follow/single-link regular checks, secret filename rejection, atomic no-clobber create and revision-checked replacement (Linux). Existing bounded fixed process tool retained, not arbitrary shell or execution of generated files. Agent tool-start persisted before any mutation; tool-end durable before another call; interrupted or killed process reconciles unknown outcomes, not automatic replay. Same-user concurrent mutation is not an OS sandbox. No real credentials, inference, external project writes or graphical window tests. Normal `--projects` preview still read-only.

Verified 17 Rust tests (including crash after actual write and before receipt, capacity/root-binding), 44 independent native contracts (5 workspace, 5 agent lab, 6 process, 6 agent transport, 5 files, 8 projects, 9 WS), 7 original Python runtime/tool-pair regressions, 13 Tauri tests and 2 executable headless startup checks: 83 passed. Rust Anything tool-pairs gate: 188 recorded / 35 new cases matched; canary not applicable. Native and Tauri all-target strict Clippy and --locked build passed, lockfiles unchanged. No graphical display. No free-form shell is enabled.

Next: integrate real-time incremental assistant/tool progress streaming into the actual native session/Workbench, not another detached transport demo. Then complete native launch/auth/provider routing using offline replay and original snapshots, with explicit credential and inference permission boundary. Do not equate fixture success with complete migration. Real projects remain unchanged.

Checkpoint 31: actual native Workbench session SSE now receives incremental public assistant output-text from HTTP Responses and TLS WebSocket (including HTTPS fallback) and live bounded fixed-process stdout/stderr. No raw reasoning or function arguments forwarded by text observer, and it is restricted to unauthenticated numeric loopback offline fixtures. UTF-8 split reads handled without changing captured result. Transient assistant and tool previews use the current durable cursor, not a new journal event; 128 KiB assistant prefix and 6000-byte tool tail. Reconnect gets durable replay/snapshot before cumulative preview, hello acknowledges only the consumed cursor, and original frontend clears/replaces the inert transient node on reconnect, commit, stop or session switch. Partial text is not adopted into transcript; interruption or restart discards it, durable tool receipts remain. No provider calls or user project writes.

Verification: 20 Rust unit tests, 88 independent native contracts (5 streaming, 11 WS Workbench, 5 agent lab, 6 process, 5 workspace, 7 HTTP, 11 TLS, 25 WS transport, 4 Chat, 4 Anthropic, 5 Files), 14 original Python streaming/server regressions, 13 Tauri tests and 2 executable headless checks, 1 Node handler DOM-stub test: 138 checks passed. Rust Anything provider-wire and bash-format gates: 463 recorded and 208 held-out match; 16 changed-answer canaries. Strict native/Tauri all-target Clippy, locked builds with unchanged lockfiles, JS syntax and clean diff; no graphical Wayland test. Earlier failed TLS fallback test was due to the test peer reading its already-consumed request body again; corrected mock framing and all 11 passed on rerun. No live credentials/model or API cost.

Next: prioritize an actual usable Rust/Tauri application launch and production-oriented native provider/account configuration routing, with explicit separated preview and real modes and safe handling of user auth. Use local mock replay plus original snapshots to validate end-to-end parity; no real credentials or real inference without authorization. Complete native primary CLI/TUI, original Workbench functionality gaps and packaging/lift. Avoid further detached fixtures unless they unblock concrete production parity.

Checkpoint 32A: added an immutable native session connection resolver, shared by the new read-only
`inspect-session-route` preflight and actual synthetic TLS account dispatch. It resolves legacy flat
config and named connection profiles, honors the active profile's flat overrides (matching Python
materialize), selects inactive profiles without inheriting active settings, and pins the chosen
account, model, reasoning effort and approved HTTPS origin before acquiring a credential. Unknown or
revoked profiles and unsupported advanced routing options fail closed; requests whose model differs
from the pinned model are refused before any credential or provider operation. Catalog and effort
normalization use existing gated Rust Anything ports. Synthetic TLS uses the pinned profile and
proves the active Alice account remains unchanged when a turn sends Bob's fixture credential. There
is no actual sign-in, quota consumption or credential access. No changes to the production CLI,
Tauri launch or live user configuration stores; this is a routing foundation, not production cutover.
The next step wires this resolver into an explicitly authorized native application mode and credential
storage/refresh, then production agent dispatch and packaging. Advanced gateway/model options, other
providers, production tool boundaries and live account tests remain open.

Verification 32A (Linux, Rust 1.97.0): 20 native unit tests, 16 auth/TLS contracts, four session-route
contracts (including 24 catalog/effort subcases against the Python originals), and six snapshot
regression contracts: 46 tests passed. Native locked build and strict all-target Clippy passed, after
a behavior-preserving fix of a pre-existing manual-multiple-of lint. No new dependencies or lockfile
changes. Tauri build/graphical validation remains pending: this executor lacks GLib/GIO, GTK and
WebKitGTK development pkg-config definitions. Do not merge or replace a stable installation solely
on these native results. No actual model requests.

Checkpoint 32A audit repair (30 December): all five reproduced findings from the offline migration audit
now have regression coverage and fixes. Snapshot readers check descriptor link count and device on Unix
and use nonblocking no-follow opens; directory traversal checks device identity. Workbench UI state
accepts up to 16 MB per state request and bounds saved values to 24 MB (the native atomic file cap is
32 MB). Same-scope live tickets are reused and renewed, preventing unnecessary session reloads and
ticket exhaustion; cross-scope tokens remain invalid. The session route now uses the original
provider request builders to pin reasoning, standard service tier and output-cap fields before
credential access; inconsistent controls are rejected. The mixed whole-key versus per-entry revision
defect is fixed in both native and Python persistence without dropping independent tab updates.
The navigation fixture includes the real native preview cleanup helper. Tests: 221 native HTTP/TLS/
WS/agent/session contract executions passed, 21 native Rust unit tests, 20 focused Python tests
(including 17 navigation scenarios); locked native build and strict all-target Clippy pass. No
new dependencies or lockfile changes. No real authentication or inference. Tauri metadata and
headless parser can be audited independently; full Tauri desktop build/GUI validation is still
pending due to missing Linux development packages. Keep the pull request a draft until this gate
and further production-mode tests are complete.

Checkpoint 32A desktop validation (30 December): the audited tree
`1ae0f48dddc39336b01beb3b602e07d8a95c63f0` was built from the exact published commit
`baa39b3792609990843f9ac15e781ca85acae179` using Rust 1.97.0 on Debian 13.
Official signed Debian snapshot development packages were downloaded and extracted
into a private sysroot, with existing exact SONAME links and missing official runtime
packages in a separate overlay. No system installation or repository dependency changes.
PKG_CONFIG_SYSROOT_DIR/PKG_CONFIG_PATH pointed at the extracted metadata. Actual
`cargo build --locked --manifest-path desktop-tauri/Cargo.toml` passed; ldd reported no missing
libraries. The real executable passed `--headless-check` (offline session and composer)
and `--demo-quota --headless-check` (synthetic 5h/7d indicators), using an empty temporary
home. The desktop test binary passed all 13 tests, including persistent sessions, project
selection, attachments and quota. All-target Clippy with -D warnings also passed. No actual accounts or provider requests.
GUI rendering on physical Hyprland/Wayland remains unverified: the cloud executor has
no graphical display and denies creation of Unix-domain sockets. This checkpoint
validates the desktop preview build and headless behavior, not replacement of the
production Electron application. Real provider/credential and production-mode
integration remain the next milestone.

Checkpoint 32B: native read-only preflight for an explicitly selected original FreeHand
home. Both freehand-native inspect-config and Tauri --inspect-config call the same
LegacyStore/PreparedSession implementation. The operator supplies an absolute directory,
approved HTTPS origin and optionally a connection ID. The directory must be owner-only,
with no symlink component; auth.json files must be private and config.json may retain the
original Python writer's ordinary read permissions inside that private directory (never
group/other writable). Files are limited to 1 MB, checked for owner, same device, single
link and regular type before and after nonblocking no-follow open. No ambient HOME,
environment keys, migration writes, auth refresh, credential dispatch, browser or provider
connection are implicit. Only route metadata is returned; raw input bytes and parsed string
values are wiped on drop, without claiming memory locking or encrypted storage. Existing
FreeHand auth.json is deliberately compatible private JSON, not an encrypted keyring.
Missing auth is treated as no sign-in; revoked or missing selected accounts fail closed.
Windows preflight fails closed until native ACL/handle checks are implemented.

The marked synthetic auth lab now reads the same original config.json through the retained
directory descriptor, prepares and pins the selected profile, and uses its established
loopback TLS/refresh transaction. Inline routing overrides cannot be mixed with
saved_config. The existing fixture account directory identity is checked after open, and
credential/lock reads reject device changes and use nonblocking opens. The original
Python writer exposed an otherwise incompatible 0644 config mode during differential
testing; the revised checks permit it behind the 0700 root without weakening auth.json.
The new tests use synthetic data written by the original Python Store and session writer,
exercise both native executables, malformed JSON, links/FIFO, file modes, bounds, explicit
origin, two profiles, revoked account, ambient key refusal and byte-for-byte preservation.
Actual TLS refresh updates only the pinned mock account and preserves the original config.

Still not production inference: the inspect commands do not launch a GUI or authenticate,
and the saved-config dispatch is fixture-only. Production OAuth, token management, real
provider dispatch and permission-aware tools, CLI/TUI, packaging and real graphical
Wayland smoke tests must be completed before replacing Electron. Do not use actual account
files or inference in the laboratory.

32B verification: all 231 native contract cases passed across the full standalone run
(230 passed, one desktop-only check skipped) and the separate actual Tauri preflight run
(all eight passed, including the skipped case). 22 native Rust units, 14 Tauri tests,
both actual headless executable checks, locked builds and strict Clippy (native and
desktop) passed. No graphical display was used; no inference or real accounts. No lockfile
changes. The base of this stage is ddd82305373ca87a86b7e99c4c8b39d82ca4d502.

Checkpoint 32C: the original-store route and account transaction are now one
immutable BoundSession capability, tied to the retained directory descriptor.
Both inspect-config entrypoints resolve the very same object without granting
dispatch. AuthLab's refresh transaction (including original Python-compatible
auth.lock and atomic private auth.json replacement) is shared internally by
the original and synthetic modes. Only the chosen account or saved API-key
name can supply a credential; changed active connection/account settings
cannot reroute an already-bound session. Original mode rejects fixture tokens,
fixture mode rejects non-fixture tokens, and the two refresh client modes cannot
be interchanged. The original OAuth refresh target is fixed to auth.openai.com;
the actual provider endpoint comes from the approved pinned route, not a
subsequent request. Parsed auth/refresh values and replaced token values are
wiped on release where managed (not a guarantee of locked memory).

The marked auth-lab-call saved_config path invokes the new shared dispatch
boundary, using its explicit numeric-loopback TLS CA and offline model only.
The library exposes dispatch_live only to a future trusted application caller
that supplies explicit operator approval; the current CLI/Tauri expose no
live dispatch action. Wrong model, lack of approval and wrong store/transport
mode are rejected before a provider operation. Original-schema unit tests
use canary credentials and a compile-time test-only refresh response, never
the network; production code has no injectable refresh reply. They cover
concurrent refresh exactly once, pinned account despite switching defaults,
terminal versus malformed responses, cancellation, scope withdrawal, key
selection, marker rejection and preservation of unrelated account and schema
fields. Existing TLS contracts exercise real loopback dispatch. No real
credential store, login, quota or provider call was exercised.

Next: wire BoundSession into the actual permitted Workbench session actor and
native CLI/TUI entrypoint, with an explicit user-facing live-action permission
gate and safe workspace tools; complete production OAuth login and quota
wiring, replay, packaging and a graphical smoke test. No cutover or claim of
production readiness until those gates are met. Base: 7343bd4ecaf3c450f542e9f471a3bf8e3d3964e7.

32C verification: 27 Rust unit tests (five new original-mode tests), 230 of
231 contract cases in the full standalone suite plus the separately run
desktop-only preflight case (8/8 standalone + actual Tauri preflight), 14
Tauri tests, native and desktop locked builds, strict all-target Clippy and
both actual executable headless checks with empty temporary homes. ldd
reported no missing libraries with the isolated Debian runtime overlay.
No real provider, real credentials, account sign-in or physical GUI used.
Both lockfiles unchanged.

## Checkpoint 33 — native bound text actor (2026-12-30)

Base: 3ed2f7725c12aa4617b08a0fff4c3415580f0496. The Workbench actor can
now use the same immutable BoundSession that previously existed only at
the provider boundary. The explicit CLI and Tauri connected-text launch
requires operator approval and separate private absolute auth/conversation
directories. A mode/route/auth-directory marker prevents cross-account or
offline adoption of the store. Configuration is pinned before any provider
call, with one response per turn and no tools, project access, attachments,
queued messages or automatic login. Provider calls remain opt-in; no real
provider or real user store was exercised. The synthetic counterpart proves
the entire actor/desktop path through marked credentials and loopback TLS.
The service label and model/effort queries reflect the bound mode; actual
live token streaming, safe workspace tools, OAuth and quota UI, native
interactive CLI parity, operational packaging and graphical verification
remain pending.

Verification: 27 Rust unit tests, 15 Tauri tests, both locked builds,
strict all-target Clippy for both manifests, full standalone contract
suite (235 cases including two desktop-only skips), both skipped desk
checks separately passed with the compiled Tauri binary; the final
five-case bound suite also passed including an added hardlink rejection.
Actual Tauri offline and synthetic quota headless checks passed with empty
temporary homes; ldd found no missing libraries with the isolated runtime
overlay. No paid calls or physical GUI tests were made. No lockfile changes.
Direct commits on feat/rust-migration only; main and the operational branch
must remain unchanged.

## Checkpoint 34 — protected streaming + native terminal (2026-12-30)

Base: 5576d0b9af5ac73c13f13c517b564bf0a896438e. The bound actor now
uses the authenticated Responses HTTPS observer without changing the
generic/WebSocket fixture gates. Literal bearer echoes spanning SSE deltas
are blocked before preview; a possible partial prefix is withheld, and only
validated terminal text is durably committed. Preview/cancellation/crash
recovery uses the existing native Workbench event cursor and clears transient
output without replay. No reasoning or function arguments in preview.

Per-session private random UUID v4 is persisted before provider access and
reused in prompt_cache_key/session_id header, honoring saved global cache
opt-out. Checkpoint-33 stores upgrade under lock. Live idle timeout follows
the bounded original preference (default 300 s), hard total 2400 s; test
peers retain short deadlines. Bound usage counts only observed completed
responses; input/output, cached/reasoning subsets, no estimated quota or
billing. Synthetic mode model_calls remains zero. Interrupted/lost responses
can still consume provider quota.

Added actual native `ask-connected-text` and `ask-bound-fixture` terminal
JSON-lines entrypoints: same actor, resume by explicit conversation ID,
incremental preview, Ctrl+C and no exposed bearer/ticket URL. No shell or
project tools exposed yet. Remaining production cutover: trustworthy
workspace/bash capability allowing the real FreeHand tool loop, interactive
TUI/native OAuth and quotas, ACP/other providers, packaging and actual
Wayland GUI/replay. Do not claim complete or overwrite the stable runtime.
No real account, provider, inference or quota was exercised.

Verification: 27 native Rust unit tests, 15 desktop Tauri unit tests,
locked builds for both, strict all-target Clippy for both, 19 contracts
including actual Tauri preflight, bound TLS headless, terminal SIGINT and
resume; full standalone regression suite (241 cases: 239 passed and two
desktop-only cases separately passed) and actual offline/demo-quota headless checks. The SIGINT case was added after full discovery began; it passed independently and in the 19-contract run.
No lockfile changes. Direct commits on feat/rust-migration only.

## Checkpoint 35 — bounded connected development tools (2026-12-30)

Base 355186fb50fd2eaa4f7775eb3fa4e90570c58d78. New explicit workspace
launch capability is separate from text-only mode. User selects one private
absolute Linux root, disjoint from auth/session state. Retained root identity,
directory-inode advisory lock (no project lock file), same-mount checks
(statx), owner/device/link checks, capability-relative paths and atomic
no-clobber create / revision-checked exchange replacement. Nested visible
directories supported; no arbitrary deletion, mkdir, hidden paths, credentials
or shell. Root changes fail closed. External editors may race: exchange checks
prior data and preserves uncertain outcomes; no automatic mutation replay.
The binding is persisted with the existing approved account/model marker.
Synthetic counterpart requires a marked workspace and auth fixture, local TLS.
Actual CLI/Tauri support explicit separate live/workspace flags, and synthetic
headless mode; live headless is rejected. Provider receives only workspace_files,
one call per round, up to eight responses/seven tool rounds, whole-turn guard
and durable tool intent/result. Usage totals reflect observed completed
responses without asserting quota. Account credential echoes are refused,
including an allowed text file containing a literal selected token.

Bubblewrap is installed on the cloud host but the only benign isolated-network
probe failed: "loopback: Failed to create NETLINK_ROUTE socket: Operation not
permitted". No shell implementation or unsandboxed fallback enabled. This is
an environment blocker for actual isolated-shell tests, not proof about the
user's EndeavourOS. Continue with native account login/quotas and interactive
CLI/packaging while designing fail-closed shell capability; verify it on a
permitted real Linux sandbox before enabling/declaring parity. Keep stable
Electron/Python untouched. No real account/model, quota or user project used.

27 Rust unit tests, 16 Tauri unit tests, locked builds and strict all-target
Clippy for both, 251 full standalone contract cases (248 passed, three
desktop-only passed separately). The final directory-lock variant was
retested in the 28-case bound workspace/agent + Tauri preflight contract run,
all passed; actual offline and demo-quota headless also passed. Full suite
started before the directory-lock refinement, which affects only the bound
workspace capability. No physical GUI or mount/namespace creation test was
performed. No lockfile changes. Direct commits only on feat/rust-migration.

## Checkpoint 36 — approved personal plan quota (2026-12-30)

Base f81b0d5dd07e54443123eb43b3164eea62949ca2. A new explicit launch option
`--operator-approved-quota ABS_CODEX ABS_CODEX_HOME` is wired into the live
connected text/workspace Workbench route and Tauri launch. Native terminal
`quota-connected` reads the same route without opening a model turn. Executable
and private Codex home are deliberate operator choices, separate from FreeHand
auth, state and workspace; path identities are rechecked. No ambient API keys or
HOME are passed to the subprocess. Initialization, account/read without forced
refresh, account/rateLimits/read and account/read again are the only live
protocol messages. If the first identity is unverified, no limits request occurs.
The local account must be the same selected personal-plan email (Codex lacks a
registration/subject ID in this RPC), with unique email in the FreeHand store.
Nonpersonal workspaces, mismatched plan, changed identity/path, sign-out or failed
requests report no windows. No cached success after verification failure.
Bound sessions cannot request another account; 60-second cache with checked time.
The existing rings and account-wide source labeling consume the returned
5h/weekly windows; no model-specific quota is invented. Official schema:
https://github.com/openai/codex/blob/main/codex-rs/app-server-protocol/src/protocol/v2/account.rs

Live login is still required separately. Do not claim actual account parity from
the synthetic stand-in: no real login, refresh, inference, quota or customer files
were accessed. Next: make native OAuth a complete explicit operator flow with
signature verification using OpenAI JWKS and verified issuer/audience/nonce/scopes.
See https://developers.openai.com/siwc/token-sharing-open-source/sign-in and
https://developers.openai.com/siwc/token-sharing-open-source/profiles-and-sessions.
Reuse callback/PKCE/cancel/atomic store logic, but never accept the synthetic token
validation in the production path. Protect id_token_hint from UI/logs and launch
the approved system browser only by a human action. Preserve each registration;
the original store's subject-keyed format cannot safely overwrite a different
client ID for the same subject. Use signed synthetic JWKS and real wire contracts
to test the production path without actual provider interaction. Continue TUI,
ACP/providers, isolated Bash and Linux packaging/physical Wayland checks.

Verification on final files: 27 native unit tests, 17 Tauri unit tests, locked
builds, strict all-target Clippy in both crates, 22 targeted quota contracts
(including synthetic app-server against the actual production launch/HTTP/CLI),
28 bound workspace/text and original-store desktop contracts, actual offline
and synthetic demo-quota Tauri headless checks with empty HOME. Full final
regression: 260 contracts with actual Tauri binary supplied, all passed.
The initial full run started while account verification/fixture schema were
being edited and reported four failures in the old stand-in; the complete final
rerun passed with no source changes during execution. No physical GUI test.
No lockfile changes. Direct commits only to feat/rust-migration.

## Checkpoint 37 — signature-verified native OAuth and account lifecycle (2026-12-30)

Base 087c579e5f56470ec29bb8097218fde5364c503b. Native CLI `accounts-native`,
`login-native`, `select-native`, `logout-native` and corresponding Tauri
executable commands are now implemented, documented, and explicit. Approved
Linux browser launch uses the fixed OpenAI authorization origin, not an
arbitrary URL; authorization transaction URL is not printed to stdout/stderr.
No optional ID-token or email hints are passed in process arguments. The operator
must complete their sign-in in the system browser. Session callback uses exact
127.0.0.1 redirect, per-attempt state/nonce/PKCE, one-use code, original
host ID and issued client ID. Fixed issuer JWKS RS256 verification uses ring
0.17.14 already present in both dependency graphs; no new transitive dependency.
Checks issuer, audience/azp, nonce, expiration/iat, optional nbf, sid, at_hash.
Never forwards credentials on redirect. Scope grant is evaluated fresh rather
than inheriting old plan usage. Separate native signed fixture requires a distinct
private marker and laboratory token prefix; no real token is sent to its peer,
and no marked fixture can bind a live actor. Existing registered subjects cannot
be overwritten by another client registration, including the subject-keyed
original format limitation. Reauth and logout explicitly select the registration;
selection changes only the active store field, not bound sessions or profiles.
Remote sign-out failure is distinguished from local clearing.

11 signed OAuth contracts (actual local TLS and generated RSA keys, including
real Tauri executable account metadata/selection and marker refusal). Old
synthetic OAuth/refresh path remains tested. Actual live consent/login, real
quota and GUI interaction were not performed. The system browser path is
implemented but awaits user-side physical smoke testing. No game files involved.

Next: graphical Workbench account management using this shared native flow.
Original workbench.js calls /api/login and polls /api/settings signin; ensure
explicit operator-selected private home and mode, safe cancel/expiry, no URL or
token material in renderer, unchanged bound route, signed mock tests for
complete interaction. Avoid automatic login or inference. A stand-alone first-run
account manager before launching a bound runtime is acceptable if integrated
from Tauri and preserves account/session separation. Then continue interactive
CLI/TUI, ACP/other providers, safe Bash/installer and real Wayland smoke.

Final verification: 271 regression contracts (actual Tauri supplied), all
passed; 27 native and 18 Tauri unit tests, both locked builds and strict
all-target Clippy, 11 signed OAuth contracts, empty-HOME offline and demo-quota
Tauri headless checks; no missing dynamic libraries. Lockfiles each add one
direct dependency edge to existing ring; no resolved version changes.
Direct commits only on feat/rust-migration.

## Checkpoint 38 — graphical native account management

Base 12ef31f51a5d542a0c915e62dbe443cd3b563648. New explicit
`web-account-manager ABS_AUTH --operator-approved-oauth` and Tauri
`--account-manager ABS_AUTH --operator-approved-oauth` launch the standalone
pre-session account window. It reuses the Workbench's CSS/tokens/logo and plain
HTML/CSS/JS. Separate loopback server with exact Host/origin, per-launch bearer
ticket stripped from address, same-origin JSON mutation checks, body/field
bounds, no agent/project/model endpoints. Retained selected directory, directory
lifetime lock (no startup lockfile), one active operation, synchronized metadata
and operation status, cancelled/expired OAuth cleanup and confirmation for
logout. Sign-in opens the system browser only as an explicit action; no
authorization URLs/provider secrets sent to renderer (signed fixture handoff
only through a private marked-store file), no real sign-in or model call.
Select changes the next launch's active account, not pinned sessions or
connection profiles; new account keeps the current selection if it exists.
A two-step pre-session window is implemented, not the existing connected
Workbench Settings pane. No physical GUI/display validation in cloud; actual
Tauri executable provides fixture-only headless check and manager HTML/HTTP
and JS event-handler tests cover user actions. Native/desktop launch guide updated.

Next: interactive native CLI/TUI over the same connected runtime, not another
one-shot command. Refactor cli_text.rs one-turn stream into a reusable per-turn
event sink while preserving current JSONL command compatibility, resume/session
IDs, cursor/interrupt/terminal durability and no replay. Offer interactive
continuous prompt, visible streaming/tool/usage status, session creation/list/
resume, explicit exit and Ctrl+C. Keep escapes/control characters safe,
no ambient auth/project; synthetic TLS test via actual terminal/PTY or pipe.
Then ACP and broader provider modes; integrate in-session account navigation
and packaging/Wayland checks. Bash remains fail-closed until isolated test
environment is available. No claim of full parity yet.

Verification: 279 final regression contracts with actual Tauri executable all
passed (including 8 dedicated manager contracts with signed responder,
authorization/cancellation/concurrency, actual desktop headless and independent
renderer click/poll/confirm test). 27 native and 19 Tauri unit tests; locked
builds and strict all-target Clippy both; actual isolated empty-HOME offline/
demo quota headless checks. No missing dynamic libraries and no lockfile
changes. No physical GUI or real account/provider interaction. Only direct
commits in feat/rust-migration.

## Checkpoint 39 — interactive native terminal

Base 0dab6b7120460de823ece3b9618fdda0937692ff. The one-shot JSONL
terminal commands now share a per-turn event sink. New
`terminal-connected-text` and `terminal-connected-workspace` retain the same
approved native HTTP/SSE server and account binding across submitted prompts.
A bounded line reader permits Ctrl+C while idle or during the active turn.
Commands /help, /new, /resume ID, /sessions, /status, /quit, and EOF do not
invoke models. In the append-only terminal, previews stream incrementally,
matching durable final text is not printed twice, corrected final text
supersedes previews, and cancelled/uncommitted preview is marked discarded.
Tool names/status only; no arguments/output, raw tickets or credential material.
Control characters escaped; no automatic turn retry after stream failure.
Model/connection/workspace selection still explicit before launch. No
new dependencies or changed lockfiles. This is a line-oriented terminal,
not full parity with the original rich TUI.

Six new real-process contracts exercise zero-request slash commands, bounded
input, multi-turn context and resume/new, streamed response printed once,
escaped control characters and Ctrl+C cancel/continue, idle Ctrl+C without
EOF, and the bounded workspace tool loop. Old single-shot JSONL behavior and
resume/interrupt contracts retained. All targeted contracts passed (24 run,
2 desktop-only cases skipped in targeted run). No live account or quota.

Next: ACP v1 adapter using the same LocalClient/turn machinery. Read
`docs/acp.md`, `src/freehand/acp.py`, `src/freehand/acp_mcp.py` and
`tests/test_acp.py`; consult official ACP v1 protocol. Keep an explicit
approved workspace and account at startup; reject arbitrary client cwd,
unsupported prompt blocks and MCP servers; expose only implemented
capabilities. Bounded JSON-RPC newline framing, initialize, new/load as
supported, prompt, notifications and cancel independent of blocked prompt.
No new provider requests from handshake or list and no replay after loss.
Independent protocol peer tests. Broader provider modes, production sandbox,
account navigation inside connected Workbench and real Tauri packaging/
Wayland still open.

ACP reference for next stage: https://agentclientprotocol.com/protocol/v1/initialization
and https://agentclientprotocol.com/protocol/v1/prompt-turn plus
https://agentclientprotocol.com/protocol/v1/session-setup. ACP v1 baseline
requires text AND resource_link prompt blocks (represent links inertly,
never fetch them); optional richer blocks must be accurately advertised.
Do not advertise loadSession until entire durable history can be replayed
without executing tools. session/cancel must resolve the original prompt as
cancelled after agent cleanup, with updates before its response.

Final verification: 285 regression contracts passed with actual Tauri executable
(183.143 seconds, no skips); 27 native and 19 desktop unit tests, locked
builds and strict all-target Clippy both, actual Tauri empty-HOME offline and
demo-quota headless checks; no missing dynamic libraries. No live inference,
real account, or physical display testing. Six new terminal contracts.

## Checkpoint 40 — restricted native ACP v1

Base eb7e465681b90217230f25b3f546dfd1cf83ad1e. Explicit commands
`acp-connected-workspace ABS_STATE ABS_AUTH ABS_ROOT APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-live --operator-approved-workspace`
and marked `acp-bound-workspace-fixture`. Reuses LocalClient, durable native
server and one-turn event sink. External cancellation shared with the terminal
via a pinned future; early cancellation before POST avoids a new turn, in-flight
submission is not retried, active interruption waits for terminal/idle. JSON-RPC
v1 initialize/new/prompt/cancel and session/update; bounded stdin and stdout
queues, four concurrent session turns, busy and duplicate request ID rejection,
text/resource_link inert references, only approved cwd and empty MCP list.
No model request for handshake/new, exact account pinned, private arguments
and raw output not projected, tool call IDs paired, incremental assistant
chunks and durable final dedupe, cancellation response follows updates.
EOF cleanup cancels active turns; failed ambiguous session cannot submit again.
No arbitrary client root/MCP/system prompt/settings or new dependencies.
Explicitly unsupported: loadSession (entire history replay not yet migrated),
attachments, client-supplied MCP, client terminal/fs, richer ACP capabilities
and full provider parity. Original Python ACP remains available.

Eight subprocess contracts on independent marked TLS workspace/auth exercise
validation/no inference, inert links, actual workspace tools + continuation,
stream once, independent/concurrent sessions, busy/duplicate ID, cancel one
and continue, EOF cleanup closed stdout and oversized frame rejection. Existing JSONL and
interactive terminal contracts retained.

Next: production-origin-bound API-key Chat Completions and Anthropic native
actor integration using existing reviewed transport/builders and explicit
operator-selected profile + private auth/config. Preserve model-facing
protocol and existing account isolation; no live request in tests, no paid
API. Extend actual Workbench, terminal and ACP route, with synthetic TLS
fixtures and explicit model/profile. ACP replay (complete history, no
execution) and optional MCP/attachment capabilities remain open. In-session
account navigation, genuine sandboxed Bash (fail closed until available),
packaging/Wayland and install smoke must still be finished. No claim of full
migration.

Final verification: 293/293 regression contracts with actual Tauri executable
(no skips, 194.137 seconds), including 8 ACP contracts. 27 native and 19 Tauri
unit tests; locked builds and strict all-target Clippy both, isolated empty-HOME
offline and demo-quota Tauri headless checks; no missing dynamic libraries or
lockfile changes. No real provider, account, quota or physical GUI testing.

## Checkpoint 41 — actual API-key provider binding and session actor

Base d681f55fe64fe0ee2b19f8e30ef239a3e99c19bc. Separate explicit
API-key launch modes (billable if user submits prompt): native
web/ask/terminal-api-key-text, web/ask/terminal/acp-api-key-workspace;
Tauri --api-key-text and --api-key-workspace. Require
--operator-approved-api-key and workspace approval where relevant.
Original --operator-approved-live plan mode remains ChatGPT only.
No inference at startup, no ambient keys, no fallback, no authenticated
dispatch in tests. Supports official API-key Responses, approved HTTPS
OpenAI-compatible Chat and Anthropic Messages via existing LegacyStore,
BoundSession, provider-specific exact builders, TLS and credential guard.
Existing ChatGPT route/storage marker unchanged. New API binding includes
provider name; per-session config and durable metadata pin protocol.
Native live observer uses protected literal credential filtering for all
three, input credentials prevented from entering the session, selected-key
workspace result withheld. Quota only ChatGPT; missing usage in Chat or
Anthropic not counted as reported, cache-write included as subset of input
on new API modes; no invented billed costs. Credential tests all synthetic.

Generalized durable begin/checkpoint/repair to protocol-specific calls,
results and message shapes; unknown intent repair reports uncertainty
without replay; old Responses fixture and ChatGPT scenarios retained.
Actual Workbench/terminal/ACP tested, Tauri mode parser and marked desktop
fixture tests. No live provider/account/network inference or physical GUI.
API-key live preflight uses a reserved invalid domain and a fake private
saved key, without submitting prompts.

Next: prioritize real user workflow and remaining migration gap. ACP
session/load must replay entire durable journal/history, no tools execute;
existing `docs/acp.md` and original `acp.py` are reference, bounded pagination
and truthful capabilities. Connected Workbench graphical account/settings
navigation must not rebind a running actor; restart into explicit selected
route only, stable Python/Electron unchanged. Safe production Bash requires
an actually verified sandbox; cloud bwrap denied (do not bypass). Packaging,
actual physical Wayland smoke, full replay and final compatibility review.
Do not claim complete until cutover validated. Vertex, Azure, Bedrock, Copilot,
advanced gateway options, richer ACP, full production shell remain unsupported
in this Rust preview.

Final verification: 304/304 full regression contracts (197.231 seconds, no
skips), including 11 new bound API-key contracts and actual Tauri executable;
28 native and 20 desktop unit tests; locked builds and strict all-target
Clippy both; isolated empty-HOME offline/demo-quota desktop headless checks;
no missing dynamic libraries or lockfile changes. Profile metadata credential
guard is included in this final build; no actual model call or paid API use.

## Checkpoint 42 — native ACP durable session load

Base c7551fde7667eea413400b27082c460b7cb85752.
ACP v1 session/load now replays the complete supported native durable text
history from the selected workspace and immutable route, without access to
other stores or provider requests. It uses a private in-process snapshot
rather than a new HTTP route or clipped Workbench history. Validates the
journal, transcript/last-good hash, message index, provider-specific
tool pairs and ordered assistant segments, session affinity and workspace
identity under the existing capability/lock. New bound checkpoints persist
a committed journal digest in the existing redo transaction; old histories
are cross-checked against the provider transcript. The restricted live ACP
privacy policy is preserved: title/status only, never raw tool args/results.
Stable historical IDs, bounded replay queue and deadline, exact cwd/empty
MCP, no load on a busy connection or duplicate ID; unsupported or malformed
history fails before notification. No session/list or original Python
session adoption. Full actual GUI, advanced provider families, MCP and
production shell remain pending.

Next: connected graphical account/profile management with explicitly
selected restart, no in-flight route switching. Then remaining safe
execution and actual package/Wayland validation. No arbitrary unsandboxed
fallback; the stable Python/Electron build remains the user-facing baseline.

Final verification: 309/309 full regression contracts with actual Tauri
executable (203.545 seconds, no skips), 28 native and 20 desktop unit tests,
locked builds and strict all-target Clippy for both, isolated empty-HOME
offline and demo-quota Tauri headless checks; no missing dynamic libraries.
Five added ACP contracts include cancelled turn, 150-turn pre-digest history
(300 notifications), malformed/altered/wrong-scope refusal, restart without
rewriting tools and all three explicit API-key protocols. No actual provider
request, user account, paid API, or physical GUI in validation.

## Checkpoint 43 — connected desktop account manager

Base af0531d76c46f2bcc3cf715dcbf9ec6f009054cf. Tauri Connections menu with
Ctrl+Shift+A opens a separate actual local account-manager window for live
connected modes, not an HTTP process launcher. NativeServer atomically pauses
the bound Lab only when idle, verifies state/auth directory identity,
refuses new sessions and prompt dispatch while paused, and retains the pause
until all manager work is shut down. Existing standalone manager preserved.
The account manager lists the pinned current route and eligible saved
profiles under the approved origin and auth kind; credential-bearing profile
metadata is refused. A user-selected separate existing private empty state
root is preflighted without writing it. The planner outputs a safely quoted
next launch command with explicit approvals and exact route fingerprint.
Actual Tauri launch resolves the route and refuses drift before opening
bound storage or calling any provider. The command is not executed by the
renderer. Automatic in-app relaunch and a graphical physical smoke test are
not yet complete; the user can close the previous desktop and run the
prepared command. No change to stable Electron, existing conversations,
default profile settings, model-facing prompts or actual account data.

Next: executable production sandboxed Bash is the core remaining gap.
Prior cloud bwrap namespace probe failed; no unsafe fallback or bypass.
Implement a fail-closed production execution capability and useful
independent contracts, then validate real installed Tauri Wayland on an
appropriate permitted computer; keep previous app usable. Automatic account
relaunch can build on the checked launch planner. Full migration not yet
claimed. No PixelArt CLI work until genuine completion.

Final verification: 309/309 full regression contracts with actual Tauri
executable (201.913 seconds, no skips); 29 native and 21 desktop unit tests,
including the atomic pause boundary and production-shaped private fake
account integration with checked next-launch route and preserved previous
session. Renderer click handlers tested, locked builds/strict all-target
Clippy both, isolated empty-HOME offline and demo-quota headless, ldd clean.
No physical GUI, actual model requests, actual accounts or quota consumed.

## Checkpoint 44 — opt-in isolated Bash implementation

Base 0f4230324792b29416e13f19f8c962d5fa4868f6. Added explicit ChatGPT and
API-key isolated-shell modes (CLI web/terminal/ask/ACP and Tauri), not
replacing text/file-only or stable runtime. Actual model tool schema and
bound actor dispatch only bash in this new mode, persisted start/result and
execution-unknown policy, observed bash count, explicit separate state marker.
A fixed root-owned non-setuid Bubblewrap launcher, unprivileged child before
async runtime, exact workspace descriptor bind after identity and bounded
entry scan, no ambient env/host home/auth/state/IPC mounts, mandatory PID/user/
network/etc namespace isolation and no further userns, read-only distro
runtime, bounded output/timeout/prlimit and no detached work. Startup
self-tests using synthetic private tree verify namespace IDs, no extra FDs,
no ambient secrets, no capabilities/new privileges, outside canary, project
write, background and timeout cleanup; any failed setup blocks startup
BEFORE provider access. No real namespace test rerun in this restricted cloud
after its earlier denial; deterministic gate tests do not establish actual
confinement. User must run the documented sandbox-check on permitted
EndeavourOS. No unsafe fallback. Existing account-manager next-launch
planner preserves new mode, optional Tauri ChatGPT quota remains explicit.
Documented limitations: trusted kernel and OS packages, no hostile concurrent
same-user local changes, all explicitly approved project files visible,
not a VM or total resource quota, no network or detached jobs.

Next prioritize actual package and nonconflicting test launcher for
EndeavourOS, preserve stable FreeHand. User-level blocker for full Bash
verification is actual host test; request specific sandbox-check output and
later Wayland smoke, no repetition of denied cloud namespace/display probes.
Do not call the migration complete or replace stable before real workflow
and package tested. Automatic account relaunch/richer provider and TUI/MCP
parity remain open. PixelArt CLI deferred until genuine completion.

Final verification: 312/312 full regression contracts with actual Tauri
(195.439 seconds, no skips), 33 native and 22 desktop unit tests, locked
builds and strict all-target Clippy, isolated empty-HOME offline/demo
headless checks, no missing dynamic libraries, no lockfile changes.
The three new subprocess contracts cover missing approvals, malformed
child invocation and refusal of a live shell headless fixture; new unit
tests cover fixed sandbox argv, unsafe project entry rejection, bounded
inputs and approval gates. Actual successful namespace isolation and
Wayland remain target-host tests, not established by these results.

## Checkpoint 45 — independent native candidate and detached offline adoption

The stable Python/Electron launcher remains unchanged. Native release
packaging is opt-in and independent; the manual CI workflow builds from
locked Rust manifests, runs synthetic contracts, checks the candidate archive,
and uploads an artifact without publishing a release.

Added a Linux-only, explicitly marked detached-snapshot adoption workflow:
read-only plan with SHA-256 confirmation of source, session and destination;
validated bounded plain-text message pairs cross-checked against independently
stored journal and transcript; no original-home discovery, account/config
read, provider binding, or model call. Legacy reasoning and recognized status
notes are not transferred. Create a fresh staged offline lab and atomically
publish without replacing an existing destination. The adopted session can
reopen and continue offline; timestamps are normalized, and source files are
unchanged. Unsupported tool/image histories, edits, active or incomplete
sessions and paths outside the selected snapshot fail closed. The protocol is
documented in the native README. Do not mark an original or running store.

Fresh build after workspace reset: Rust 1.101.0, release backend locked build
completed in 3m27s, no dynamic-library omissions. Release executable SHA-256:
`cbcac55864a363210ae4590513e7209430ef231b0fae48940421700b5f2e0e3f`.
45/45 targeted contracts passed against that executable (5 adoption, 7 lab,
6 HTTP fixture, 6 session, 4 session-route, 11 WebSocket lab, 6 lab settings).
6/6 Python packaging/verifier tests passed separately. Prior 312/312 full
contracts and the actual desktop debug build were measured before the
workspace reset, not rerun against this release backend. The optimized
Tauri executable, physical Wayland window, and actual namespace isolation
remain unverified. No real model, actual account or subscription quota used.

Outstanding: richer history import and UI, model settings/drafts, real
account/provider UI and safe relaunch, PTY/MCP/project/write workflows,
native full GUI host acceptance, and complete package/upgrade tests. Retain
the default stable launcher until the acceptance checklist passes.

## Checkpoint 46 — atomic multi-conversation offline adoption

Recovered exact candidate f63c2db from its verified bundle on base c651855,
without changing stable main or feat/rust-migration. Commit d508968 adds batch
selection (1–16 explicit IDs, unique, order-independent, bounded to 1,024
turns and 8 MB of visible text). Validate every selected conversation before
staging. The digest binds each exact source history and common destination;
any changed member or selection fails closed. Publish one private offline lab
atomically without replacing existing destination; receipt maps original IDs
to new native IDs. Preserve valid custom titles, never original projects, flags,
timestamps, credentials, settings or usage. The staged directory is created
0700 and the receipt and directories are synced. Original metadata/journal/
transcript bytes remain unchanged. Single adoption uses the same staging code
and an upgraded domain-separated digest; old approvals require fresh review.

Fresh cloud Linux Rust 1.101.0 debug locked build passed; 33/33 native unit
tests, 50/50 targeted independent protocol contracts (10 import tests, of which
five are new, including real original Python runtime output using a synthetic
local Responses peer, actual server reopen of two imported histories, isolated
continuation, unchanged originals, private destination, invalid/changed
selection refusal), and 6/6 Python package/verifier tests passed. Strict
all-target Clippy passed after two mechanical lint fixes. No new Rust or
Python dependencies and no changes to lockfiles. All provider tests used
synthetic peers; no real credentials, inference or subscription quota used.
The actual Tauri release build and display remain unverified because this
fresh environment lacks GTK/WebKit development packages and the physical host.

Next: broaden adoption to tool/image history and explicit draft import, then
safe production project/workspace migration and full GUI/persistent profile
acceptance. Current importer remains deliberately offline, Linux-only, and
does not bind a migrated history to a live provider. Keep stable main and
original user state intact.

## Checkpoint 47 — explicit exported unsent drafts

The native history adopter accepts optional per-session draft.json copies of
the original Workbench's Export current draft JSON. The detached root, selected
ID and no-follow regular single-link file capability are required. Validate
exact text/files/images shape, both attachments arrays empty, no extra fields,
maximum 128,000 bytes of UTF-8 text, bounded raw file size and control characters
(except newline, carriage return and tab). Digest v3 binds exact export bytes
and presence, including a present empty draft; batch digest inherits that
binding. Re-review after adding/removing/editing a draft or upgrading importer.

The text is stored by native Lab::save_ui as freehand.drafts under the new
session ID (not original ID). It is never committed to journal/transcript,
queued or sent. The receipt contains presence and byte counts only. Original
source and nonselected files are unchanged and unselected directories never
enumerated. Files/images/unknown export shapes explicitly fail closed.
Optional draft support does not enable tool/image-history import or live
provider resume. No settings database, provider connections or auth copied.

Verification on Rust 1.101.0: locked backend debug build, 33/33 unit tests,
53/53 selected independent protocol contracts (13 adoption including 3 new
draft contracts), 6/6 package/verifier tests; strict all-target Clippy clean.
Actual Workbench bootstrap endpoint reopened after process restart, special
HTML-like Unicode text preserved as escaped JSON, edits persisted; never
submitted. Batch adoption maintains separate drafts and rejects stale digest.
Symlink/hardlink, nonempty attachment arrays, extra fields, invalid format,
oversized inputs and unexpected control characters rejected. No real account,
inference or subscription quota. Tauri optimized package/Wayland not verified
in this environment. Keep production stable unchanged.

## Checkpoint 48 — completed historical tool metadata adoption

Recover exact ba43f08 previous candidate, keeping the original stable branch.
A bounded native parser now joins finalized Responses-shaped transcript calls
and outputs by ordered call IDs, cross-checks tool name and semantic arguments
against journal order, and verifies original Bash terminal status, duration
and exit result. Completed answered/skipped request_user_input receipts are
cross-checked by digest. Unsupported tools, provider-specific tool structures
not yet supported, unknown/duplicate/orphan IDs, malformed arguments, missing
results, unresolved questions, divergent metadata, edits/rewinds and oversized
histories reject. Batch/turn/tool/event limits bound processing.

Never reopen log/output files or retain tool arguments, stdout/stderr,
questions/answers, original tool IDs or paths. Safe typed status metadata is
written through the existing native durable redo mechanism into a distinct
imported_tool journal record. Provider transcript gets only visible message
text, not replayable call/output objects. The existing Workbench renderer
projects completed historical tool cards using inert fixed text and bounded
status fields in their original order. Historical counts are separate from
actual tool/model counters (zero during import). New digest domain requires
fresh review. Raw tool text, image history, Chat/Anthropic tool history and
adoption into live execution remain intentionally unsupported.

Verification after cloud re-provision: Rust 1.101.0, native locked debug
build, 33/33 unit tests, 57/57 selected independent contracts including 17
adoption (four new: original Python runtime synthetic two Bash calls with
exit 0/7, safe question metadata, forged/missing/unbound pairs and inconsistent
Bash status), 6/6 pytest package/verifier checks and actual app.js historical
tool card renderer DOM-stub contract. Strict all-target Clippy clean.
The real original runtime fixture ran benign commands in its own synthetic
workspace, then import/reopen/continue did not execute them again; raw markers
and original paths were absent from every adopted state file. No real
credentials/model/provider requests, usage quota, or stable state touched.
Tauri optimized/physical Wayland not verified in this environment.

### Candidate-only automated acceptance gate

The existing native preview workflow now runs automatically on relevant pushes
to the exact feat/native-production-cutover branch, or explicit dispatch.
Stable main and feat/rust-migration pushes do not trigger it. Permissions stay
contents: read; no release or provider credentials. Latest candidate run
supersedes earlier candidate runs, builds both locked Rust manifests, performs
strict all-target Clippy, independent protocol and actual Xvfb GUI smoke,
packages an independent preview artifact, then verifies its checksum and
installation in a disposable HOME. Xvfb is not physical Wayland acceptance.
The trigger schema was verified locally; actual hosted execution/results
remain to be confirmed after publication.

## Checkpoint 49 — explicitly approved historical PNG attachments

Starting from the exact published candidate 9efe77a (the earlier optimized
Tauri CI gate was green), add an optional per-session import-images.json
manifest listing source SHA-256 digests in occurrence order. A finalized
Responses-style user message may have at most four input_image blocks:
embedded data:image/png;base64 or an exact freehand-image:<hash> reference
to that session's bounded, single-link, no-follow image-blobs/<hash>.
No original path, URL fetch, other session directory or unapproved blob is
opened. Exact source hash and original journal image count must agree.
Manifest presence/bytes are digest-bound and rechecked before staging
publication; mismatches or changed approvals fail closed. Limits: 64 images
and 4 MB source bytes per session, 8 MB source bytes per batch.

A conservative PNG structure/CRC/signature/dimension validator rejects
truncated/oversized/animated/unknown-profile images, external references,
SVG and other formats. Known text/EXIF/time metadata is removed; compressed
pixels remain subject to the normal browser raster decoder (no full decode
inside importer). Explicitly approved PNGs get newly numbered private
attachments, durable redo with recorded counts, transcript embedding and
the session-scoped authorized image endpoint without a project capability.
No source file path or original reference survives. Images themselves can
contain sensitive visible content; the user must review before approval.
No provider or real model is called. Draft attachments, generated/tool
pictures, other image formats and live migration remain excluded.

The cloud reset during this work; the known source changes and four
image contracts were reconstructed and revalidated from exact 9efe77a.
Fresh Rust 1.101.0 locked debug build passed, 21/21 adoption contracts
including the actual original Python runtime synthetic inline image,
metadata removal, reference+inline reopen and auth/cross-session/traversal
checks, stale digest/symlink/hardlink rejection, malformed/animated/SVG/URL
and CRC refusals. 69/69 selected offline protocol regressions including
project attachment paths, 33/33 native unit tests, 6/6 package/verifier
tests and actual app.js imported picture renderer DOM-stub contract passed.
No real accounts or user data modified and no subscription usage. A new
hosted Tauri optimized/Xvfb gate is required for this candidate; physical
Wayland remains unverified.

Strict all-target Clippy was also clean after a mechanical unit-expression
lint correction; rebuilt and repeated all 21 adoption contracts successfully.
