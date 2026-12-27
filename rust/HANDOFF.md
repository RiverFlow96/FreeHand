# Checkpoint 3 — 2026-12-27

Read MAP.md and DECISIONS.md. Original branch: feat/native-git-graph-quota at the exact baseline. Migration branch: feat/rust-migration, isolated. Checkpoint 1 and 2 published in remote migration branch, commits 549533e and ac7dc44. Main and operational feature branch unchanged.

Build and test in a fresh checkout with Rust 1.101.0, Python 3.12, uv and verified rust-anything 6.4.1:
```bash
uv sync --locked --extra dev
export PATH="$PWD/.venv/bin:$PATH"
rust-anything build rust/modelmetadata-rs
rust-anything build rust/gitpaths-rs
rust-anything build rust/gitgraph-records-rs
rust-anything build rust/gitgraph-state-rs
python rust/gitgraph-process-rs/build_bridge.py
rust-anything gate rust/modelmetadata-rs --held-out-seed 42627
rust-anything gate rust/gitpaths-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-records-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-state-rs --held-out-seed 42627
cargo test --locked --manifest-path rust/gitgraph-process-rs/Cargo.toml
RUST_ANYTHING_MODE=new pytest -q tests/test_model_metadata.py tests/test_model_efforts.py tests/test_snapshots.py tests/test_gitgraph.py tests/test_gitgraph_layout.py tests/test_gitgraph_records.py tests/test_gitgraph_state.py tests/test_gitgraph_process.py
```
Checkpoint 1 regression: 96 passed, 1 skipped; strict `new` prevents accidental Python fallback. Both unit gates passed without waivers. 864 recorded and 481 fresh/boundary/perturbed cases matched. Original Python models baseline 50 passed; original refactored Git adapter baseline 46 passed, 1 skipped. Independently, earlier version of the same Git grouping algorithm matched 250 randomly generated Windows budget simulations. No physical Windows run. No inference API calls, no real credentials. No performance measurement yet.

Known remaining limitations: 18 model metadata condition outcomes were not exercised, including malformed dict keys; preserve Python's URL and Unicode semantics when broadening tests. Snapshot resource handling (bundled, bundled_efforts, lookup) stays in original by explicit keep. Git adapter retains LIMIT and exception class so monkeypatch and platform behavior are preserved; its Rust algorithm handles large integer budgets. Neither PyO3 adapter is part of the intended final app.

Checkpoint 2: Git ref and commit record parsing factored from the existing graph without changing subprocess behavior. Both pure functions now in Rust. Exact gate: 423 recorded + 190 held-out cases, 23/23 original lines and 14/14 condition outcomes. 117 regression tests pass (1 skipped); 21 are graph integration tests, including shallow clones, malformed data/status 409, detached HEAD, merge DAG and Unicode timestamps. Wide integer conversion maintains Python semantics.

Checkpoint 3: 132 regression tests passed and 1 skipped under strict Rust bridge mode. Query validation and snapshot SHA256 fingerprints migrated with exact Python JSON byte semantics (542 recorded + 298 held-out, gate passed, 10/10 original condition outcomes; the final recording includes the temporary bridge lines in its line counter). A standalone Rust subprocess module uses Tokio, tempfile and a temporary optional PyO3 bridge. Actual git read/error differential tests and Rust process contract tests passed, including 4 MiB output overflow, a shortened timeout, optional failures and fixed environment security flags. Process I/O was manually ported and independently tested, not represented as a Rust Anything unit gate because arbitrary generated process execution is unsuitable. Linux only. An actual repository whose directory contains a non-UTF-8 byte was also validated; both the original filesystem byte path and the SHA-256 JSON fingerprint preserve surrogate escapes. The Python graph orchestration and shallow boundary file read remain.

Next: finish graph orchestration, then migrate configuration/session storage; test actual repositories (merge, detached HEAD, tags, shallow clone, stale snapshot, malformed records). Preserve error status/code, no network or hooks, output limit and cancellation. Next take settings/session storage as a separate wave. Before full app recording, inspect/document safe CLI fixtures and fake provider HTTP/SSE; do not run README inference examples with real accounts. No whole-app replay, fallback percentage, Tauri packaging, obligations closure or lift claimed. Keep current frontend intact. Use rust-anything whole-app workflow, update gates/map and deliver incremental checkpoints.

Rollback for temporary bridges: `RUST_ANYTHING_MODE=old`; the independent working feature branch remains available.
