# Checkpoint 2 — 2026-12-27

Read MAP.md and DECISIONS.md. Original branch: feat/native-git-graph-quota at the exact baseline. Migration branch: feat/rust-migration, isolated. Checkpoint 1 published in remote migration branch, commit 549533e. Main and operational feature branch unchanged.

Build and test in a fresh checkout with Rust 1.101.0, Python 3.12, uv and verified rust-anything 6.4.1:
```bash
uv sync --locked --extra dev
export PATH="$PWD/.venv/bin:$PATH"
rust-anything build rust/modelmetadata-rs
rust-anything build rust/gitpaths-rs
rust-anything build rust/gitgraph-records-rs
rust-anything gate rust/modelmetadata-rs --held-out-seed 42627
rust-anything gate rust/gitpaths-rs --held-out-seed 42627
rust-anything gate rust/gitgraph-records-rs --held-out-seed 42627
RUST_ANYTHING_MODE=new pytest -q tests/test_model_metadata.py tests/test_model_efforts.py tests/test_snapshots.py tests/test_gitgraph.py tests/test_gitgraph_layout.py tests/test_gitgraph_records.py
```
Checkpoint 1 regression: 96 passed, 1 skipped; strict `new` prevents accidental Python fallback. Both unit gates passed without waivers. 864 recorded and 481 fresh/boundary/perturbed cases matched. Original Python models baseline 50 passed; original refactored Git adapter baseline 46 passed, 1 skipped. Independently, earlier version of the same Git grouping algorithm matched 250 randomly generated Windows budget simulations. No physical Windows run. No inference API calls, no real credentials. No performance measurement yet.

Known remaining limitations: 18 model metadata condition outcomes were not exercised, including malformed dict keys; preserve Python's URL and Unicode semantics when broadening tests. Snapshot resource handling (bundled, bundled_efforts, lookup) stays in original by explicit keep. Git adapter retains LIMIT and exception class so monkeypatch and platform behavior are preserved; its Rust algorithm handles large integer budgets. Neither PyO3 adapter is part of the intended final app.

Checkpoint 2: Git ref and commit record parsing factored from the existing graph without changing subprocess behavior. Both pure functions now in Rust. Exact gate: 423 recorded + 190 held-out cases, 23/23 original lines and 14/14 condition outcomes. 117 regression tests pass (1 skipped); 21 are graph integration tests, including shallow clones, malformed data/status 409, detached HEAD, merge DAG and Unicode timestamps. Wide integer conversion maintains Python semantics.

Next: migrate read-only subprocess controls, query/state/snapshot fingerprint; test actual repositories (merge, detached HEAD, tags, shallow clone, stale snapshot, malformed records). Preserve error status/code, no network or hooks, output limit and cancellation. Next take settings/session storage as a separate wave. Before full app recording, inspect/document safe CLI fixtures and fake provider HTTP/SSE; do not run README inference examples with real accounts. No whole-app replay, fallback percentage, Tauri packaging, obligations closure or lift claimed. Keep current frontend intact. Use rust-anything whole-app workflow, update gates/map and deliver incremental checkpoints.

Rollback for temporary bridges: `RUST_ANYTHING_MODE=old`; the independent working feature branch remains available.
