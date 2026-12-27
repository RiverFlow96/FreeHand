# Port map: FreeHand

4 of 10 units have a Rust port; no original changed since it was recorded.

| Stage | Done | Progress |
| --- | ---: | --- |
| Ported | 4 of 10 units | `████████░░░░░░░░░░░░` 40% |
| Recorded | 4 of 4 ports | `████████████████████` 100% |
| Matching the original | 4 of 4 ports | `████████████████████` 100% |
| Gate passed | 4 of 4 ports | `████████████████████` 100% |
| Switched on | 4 of 4 ports | `████████████████████` 100% |

**Next:** `src/freehand/gitgraph_records.py` (gate passed): measure the speedup with `rust-anything report rust/gitgraph-records-rs`. 3 more ports have a next step in the table below.

## Ports

| Unit | Crate | Status | Cases | Last diff | Last gate | Next step |
| --- | --- | --- | ---: | ---: | --- | --- |
| [`src/freehand/gitgraph_records.py`](../src/freehand/gitgraph_records.py) | [`rust/gitgraph-records-rs`](../rust/gitgraph-records-rs) | gate passed, switched on | 423 | 423/423 | passed | measure the speedup with `rust-anything report rust/gitgraph-records-rs` |
| [`src/freehand/gitgraph_state.py`](../src/freehand/gitgraph_state.py) | [`rust/gitgraph-state-rs`](../rust/gitgraph-state-rs) | gate passed, switched on | 542 | 542/542 | passed | measure the speedup with `rust-anything report rust/gitgraph-state-rs` |
| [`src/freehand/gitpaths.py`](../src/freehand/gitpaths.py) | [`rust/gitpaths-rs`](../rust/gitpaths-rs) | gate passed, switched on | 156 | 156/156 | passed | measure the speedup with `rust-anything report rust/gitpaths-rs` |
| [`src/freehand/modelmetadata.py`](../src/freehand/modelmetadata.py) | [`rust/modelmetadata-rs`](../rust/modelmetadata-rs) | gate passed, switched on | 708 | 708/708 | passed | measure the speedup with `rust-anything report rust/modelmetadata-rs` |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| [`desktop/scripts/`](../desktop/scripts/) | caution | 30 | 1 | 99 |
| [`scripts/`](../scripts/) | ready | 87 | 3 | 74 |
| [`desktop/`](../desktop/) | caution | 44 | 2 | 86 |
| [`src/freehand/integrations/`](../src/freehand/integrations/) | caution | 199 | 1 | 66 |
| [`rust/gitgraph-process-rs/`](../rust/gitgraph-process-rs/) | ready | 16 | 0 | 100 |
| [`rust/gitgraph-process-rs/python/gitgraph_process_rs/`](../rust/gitgraph-process-rs/python/gitgraph_process_rs/) | ready | 2 | 0 | 100 |

## Port details

### `src/freehand/gitgraph_records.py` in `rust/gitgraph-records-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/gitgraph-records-rs`
- **Source:** [`src/freehand/gitgraph_records.py`](../src/freehand/gitgraph_records.py)
- **Crate:** [`rust/gitgraph-records-rs`](../rust/gitgraph-records-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitgraph-records-rs/src/port.rs), [`cases.jsonl`](../rust/gitgraph-records-rs/cases.jsonl), [`rust-anything.json`](../rust/gitgraph-records-rs/rust-anything.json)
- **Recording:** 423 cases, 82.5 KB
- **Original:** unchanged
- **Last diff:** 423/423 cases match, 2026-12-27
- **Last gate:** passed, 423/423 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `parse_ref_record`, `parse_commit_records`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 423/423 cases match

### `src/freehand/gitgraph_state.py` in `rust/gitgraph-state-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/gitgraph-state-rs`
- **Source:** [`src/freehand/gitgraph_state.py`](../src/freehand/gitgraph_state.py)
- **Crate:** [`rust/gitgraph-state-rs`](../rust/gitgraph-state-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitgraph-state-rs/src/port.rs), [`cases.jsonl`](../rust/gitgraph-state-rs/cases.jsonl), [`rust-anything.json`](../rust/gitgraph-state-rs/rust-anything.json)
- **Recording:** 542 cases, 128.7 KB
- **Original:** unchanged
- **Last diff:** 542/542 cases match, 2026-12-27
- **Last gate:** passed, 542/542 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `validate_query`, `state_fingerprint`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 540/540 cases match

### `src/freehand/gitpaths.py` in `rust/gitpaths-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/gitpaths-rs`
- **Source:** [`src/freehand/gitpaths.py`](../src/freehand/gitpaths.py)
- **Crate:** [`rust/gitpaths-rs`](../rust/gitpaths-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitpaths-rs/src/port.rs), [`cases.jsonl`](../rust/gitpaths-rs/cases.jsonl), [`rust-anything.json`](../rust/gitpaths-rs/rust-anything.json)
- **Recording:** 156 cases, 109.7 KB
- **Original:** unchanged
- **Last diff:** 156/156 cases match, 2026-12-27
- **Last gate:** passed, 156/156 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `batches_for_limit`
- **Kept in the original:** `TooLong`, `batches`, `LIMIT`
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 156/156 cases match

### `src/freehand/modelmetadata.py` in `rust/modelmetadata-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/modelmetadata-rs`
- **Source:** [`src/freehand/modelmetadata.py`](../src/freehand/modelmetadata.py)
- **Crate:** [`rust/modelmetadata-rs`](../rust/modelmetadata-rs), Python (`pyo3`): [`src/port.rs`](../rust/modelmetadata-rs/src/port.rs), [`cases.jsonl`](../rust/modelmetadata-rs/cases.jsonl), [`rust-anything.json`](../rust/modelmetadata-rs/rust-anything.json)
- **Recording:** 708 cases, 106.0 KB
- **Original:** unchanged
- **Last diff:** 708/708 cases match, 2026-12-27
- **Last gate:** passed, 708/708 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `clean`, `capabilities`, `build`, `effort_levels`, `clean_efforts`, `build_efforts`, `efforts`
- **Kept in the original:** `bundled_efforts`, `bundled`, `lookup`
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 708/708 cases match

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
