# Port map: FreeHand

2 of 6 units have a Rust port; no original changed since it was recorded.

| Stage | Done | Progress |
| --- | ---: | --- |
| Ported | 2 of 6 units | `███████░░░░░░░░░░░░░` 33% |
| Recorded | 2 of 2 ports | `████████████████████` 100% |
| Matching the original | 2 of 2 ports | `████████████████████` 100% |
| Gate passed | 2 of 2 ports | `████████████████████` 100% |
| Switched on | 2 of 2 ports | `████████████████████` 100% |

**Next:** `src/freehand/gitpaths.py` (gate passed): measure the speedup with `rust-anything report rust/gitpaths-rs`. 1 more port has a next step in the table below.

## Ports

| Unit | Crate | Status | Cases | Last diff | Last gate | Next step |
| --- | --- | --- | ---: | ---: | --- | --- |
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

## Port details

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
