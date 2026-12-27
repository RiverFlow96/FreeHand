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
python rust/session-storage-rs/build_bridge.py
python rust/gitgraph-process-rs/build_bridge.py
rust-anything gate rust/modelmetadata-rs --held-out-seed 42627
rust-anything gate rust/gitpaths-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-records-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-state-rs --held-out-seed 42627
rust-anything gate rust/session-config-rs --held-out-seed 42627
rust-anything gate rust/session-history-rs --held-out-seed 42627
rust-anything gate rust/journal-text-rs --held-out-seed 42627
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

Next: migrate live session writing and recovery state/locks, with actual journal append and deterministic local fake provider. Wire the native web-sessions reader to current stable snapshots on reopen, preserve live/remote session distinction. Continue full runtime migration, and validate Tauri when Linux dependencies are available. Keep existing frontend and production branch intact. No real accounts, paid calls, or whole-app migration claims yet.

Rollback for temporary bridges: `RUST_ANYTHING_MODE=old`; the independent working feature branch remains available.
