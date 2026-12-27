# Checkpoint 1 — 2026-12-27

Read MAP.md and DECISIONS.md. Original branch: feat/native-git-graph-quota at the exact baseline. Migration branch: feat/rust-migration, isolated. No changes to remote.

Build and test in a fresh checkout with Rust 1.101.0, Python 3.12, uv and verified rust-anything 6.4.1:
```bash
uv sync --locked --extra dev
export PATH="$PWD/.venv/bin:$PATH"
rust-anything build rust/modelmetadata-rs
rust-anything build rust/gitpaths-rs
rust-anything gate rust/modelmetadata-rs --held-out-seed 42627
rust-anything gate rust/gitpaths-rs --held-out-seed 42627
RUST_ANYTHING_MODE=new pytest -q tests/test_model_metadata.py tests/test_model_efforts.py tests/test_snapshots.py
```
Last actual result: 96 passed, 1 skipped; strict `new` prevents accidental Python fallback. Both unit gates passed without waivers. 864 recorded and 481 fresh/boundary/perturbed cases matched. Original Python models baseline 50 passed; original refactored Git adapter baseline 46 passed, 1 skipped. Independently, earlier version of the same Git grouping algorithm matched 250 randomly generated Windows budget simulations. No physical Windows run. No inference API calls, no real credentials. No performance measurement yet.

Known remaining limitations: 18 model metadata condition outcomes were not exercised, including malformed dict keys; preserve Python's URL and Unicode semantics when broadening tests. Snapshot resource handling (bundled, bundled_efforts, lookup) stays in original by explicit keep. Git adapter retains LIMIT and exception class so monkeypatch and platform behavior are preserved; its Rust algorithm handles large integer budgets. Neither PyO3 adapter is part of the intended final app.

Next: migrate Git graph parsing and read-only subprocess controls; test actual repositories (merge, detached HEAD, tags, shallow clone, stale snapshot, malformed records). Preserve error status/code, no network or hooks, output limit and cancellation. Next take settings/session storage as a separate wave. Before full app recording, inspect/document safe CLI fixtures and fake provider HTTP/SSE; do not run README inference examples with real accounts. No whole-app replay, fallback percentage, Tauri packaging, obligations closure or lift claimed. Keep current frontend intact. Use rust-anything whole-app workflow, update gates/map and deliver incremental checkpoints.

Rollback for temporary bridges: `RUST_ANYTHING_MODE=old`; the independent working feature branch remains available.
