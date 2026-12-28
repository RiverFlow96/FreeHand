# Port map: FreeHand

17 of 25 units have a Rust port; no original changed since it was recorded.

| Stage | Done | Progress |
| --- | ---: | --- |
| Ported | 17 of 25 units | `██████████████░░░░░░` 68% |
| Recorded | 17 of 17 ports | `████████████████████` 100% |
| Matching the original | 3 of 17 ports | `████░░░░░░░░░░░░░░░░` 18% |
| Gate passed | 3 of 17 ports | `████░░░░░░░░░░░░░░░░` 18% |
| Gate passed in the log, not checked here | 14 of 17 ports | `████████████████░░░░` 82% |
| Switched on | 17 of 17 ports | `████████████████████` 100% |

**Next:** `src/freehand/gitgraph_records.py` (gate passed in the log): check it on this machine with `rust-anything gate rust/gitgraph-records-rs`. 16 more ports have a next step in the table below.

## Ports

| Unit | Crate | Status | Cases | Last diff | Last gate | Next step |
| --- | --- | --- | ---: | ---: | --- | --- |
| [`src/freehand/gitgraph_records.py`](../src/freehand/gitgraph_records.py) | [`rust/gitgraph-records-rs`](../rust/gitgraph-records-rs) | gate passed in the log, switched on | 423 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/gitgraph-records-rs` |
| [`src/freehand/gitgraph_state.py`](../src/freehand/gitgraph_state.py) | [`rust/gitgraph-state-rs`](../rust/gitgraph-state-rs) | gate passed in the log, switched on | 542 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/gitgraph-state-rs` |
| [`src/freehand/gitpaths.py`](../src/freehand/gitpaths.py) | [`rust/gitpaths-rs`](../rust/gitpaths-rs) | gate passed in the log, switched on | 156 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/gitpaths-rs` |
| [`src/freehand/journal_text.py`](../src/freehand/journal_text.py) | [`rust/journal-text-rs`](../rust/journal-text-rs) | gate passed in the log, switched on | 128 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/journal-text-rs` |
| [`src/freehand/limits_policy.py`](../src/freehand/limits_policy.py) | [`rust/limits-policy-rs`](../rust/limits-policy-rs) | gate passed, switched on | 1640 | 1640/1640 | passed | measure the speedup with `rust-anything report rust/limits-policy-rs` |
| [`src/freehand/modelmetadata.py`](../src/freehand/modelmetadata.py) | [`rust/modelmetadata-rs`](../rust/modelmetadata-rs) | gate passed in the log, switched on | 708 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/modelmetadata-rs` |
| [`src/freehand/runtime/auth_policy.py`](../src/freehand/runtime/auth_policy.py) | [`rust/auth-policy-rs`](../rust/auth-policy-rs) | gate passed in the log, switched on | 1164 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/auth-policy-rs` |
| [`src/freehand/runtime/bash_format.py`](../src/freehand/runtime/bash_format.py) | [`rust/bash-format-rs`](../rust/bash-format-rs) | gate passed in the log, switched on | 276 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/bash-format-rs` |
| [`src/freehand/runtime/cache_points.py`](../src/freehand/runtime/cache_points.py) | [`rust/cache-points-rs`](../rust/cache-points-rs) | gate passed in the log, switched on | 829 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/cache-points-rs` |
| [`src/freehand/runtime/oauth_policy.py`](../src/freehand/runtime/oauth_policy.py) | [`rust/oauth-policy-rs`](../rust/oauth-policy-rs) | gate passed, switched on | 378 | 378/378 | passed | measure the speedup with `rust-anything report rust/oauth-policy-rs` |
| [`src/freehand/runtime/other_requests.py`](../src/freehand/runtime/other_requests.py) | [`rust/other-requests-rs`](../rust/other-requests-rs) | gate passed in the log, switched on | 1049 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/other-requests-rs` |
| [`src/freehand/runtime/provider_wire.py`](../src/freehand/runtime/provider_wire.py) | [`rust/provider-wire-rs`](../rust/provider-wire-rs) | gate passed in the log, switched on | 187 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/provider-wire-rs` |
| [`src/freehand/runtime/responses_request.py`](../src/freehand/runtime/responses_request.py) | [`rust/responses-request-rs`](../rust/responses-request-rs) | gate passed in the log, switched on | 758 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/responses-request-rs` |
| [`src/freehand/runtime/tool_pairs.py`](../src/freehand/runtime/tool_pairs.py) | [`rust/tool-pairs-rs`](../rust/tool-pairs-rs) | gate passed in the log, switched on | 188 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/tool-pairs-rs` |
| [`src/freehand/runtime/websocket_policy.py`](../src/freehand/runtime/websocket_policy.py) | [`rust/websocket-policy-rs`](../rust/websocket-policy-rs) | gate passed, switched on | 35 | 35/35 | passed | measure the speedup with `rust-anything report rust/websocket-policy-rs` |
| [`src/freehand/session_config.py`](../src/freehand/session_config.py) | [`rust/session-config-rs`](../rust/session-config-rs) | gate passed in the log, switched on | 357 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/session-config-rs` |
| [`src/freehand/session_history.py`](../src/freehand/session_history.py) | [`rust/session-history-rs`](../rust/session-history-rs) | gate passed in the log, switched on | 518 | not run | passed on 2026-12-27 in the log, not checked on this machine | check it on this machine with `rust-anything gate rust/session-history-rs` |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| [`desktop/scripts/`](../desktop/scripts/) | caution | 30 | 1 | 99 |
| [`scripts/`](../scripts/) | ready | 87 | 3 | 74 |
| [`desktop/`](../desktop/) | caution | 44 | 2 | 86 |
| [`src/freehand/integrations/`](../src/freehand/integrations/) | caution | 199 | 1 | 66 |
| [`rust/gitgraph-process-rs/`](../rust/gitgraph-process-rs/) | ready | 16 | 0 | 100 |
| [`rust/session-storage-rs/`](../rust/session-storage-rs/) | ready | 16 | 0 | 100 |
| [`rust/gitgraph-process-rs/python/gitgraph_process_rs/`](../rust/gitgraph-process-rs/python/gitgraph_process_rs/) | ready | 2 | 0 | 100 |
| [`rust/session-storage-rs/python/session_storage_rs/`](../rust/session-storage-rs/python/session_storage_rs/) | ready | 2 | 0 | 100 |

## Port details

### `src/freehand/gitgraph_records.py` in `rust/gitgraph-records-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/gitgraph-records-rs`
- **Source:** [`src/freehand/gitgraph_records.py`](../src/freehand/gitgraph_records.py)
- **Crate:** [`rust/gitgraph-records-rs`](../rust/gitgraph-records-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitgraph-records-rs/src/port.rs), [`cases.jsonl`](../rust/gitgraph-records-rs/cases.jsonl), [`rust-anything.json`](../rust/gitgraph-records-rs/rust-anything.json)
- **Recording:** 423 cases, 82.5 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `parse_ref_record`, `parse_commit_records`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 423/423 cases match

### `src/freehand/gitgraph_state.py` in `rust/gitgraph-state-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/gitgraph-state-rs`
- **Source:** [`src/freehand/gitgraph_state.py`](../src/freehand/gitgraph_state.py)
- **Crate:** [`rust/gitgraph-state-rs`](../rust/gitgraph-state-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitgraph-state-rs/src/port.rs), [`cases.jsonl`](../rust/gitgraph-state-rs/cases.jsonl), [`rust-anything.json`](../rust/gitgraph-state-rs/rust-anything.json)
- **Recording:** 542 cases, 128.7 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `validate_query`, `state_fingerprint`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 540/540 cases match

### `src/freehand/gitpaths.py` in `rust/gitpaths-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/gitpaths-rs`
- **Source:** [`src/freehand/gitpaths.py`](../src/freehand/gitpaths.py)
- **Crate:** [`rust/gitpaths-rs`](../rust/gitpaths-rs), Python (`pyo3`): [`src/port.rs`](../rust/gitpaths-rs/src/port.rs), [`cases.jsonl`](../rust/gitpaths-rs/cases.jsonl), [`rust-anything.json`](../rust/gitpaths-rs/rust-anything.json)
- **Recording:** 156 cases, 109.7 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `batches_for_limit`
- **Kept in the original:** `TooLong`, `batches`, `LIMIT`
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 156/156 cases match

### `src/freehand/journal_text.py` in `rust/journal-text-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/journal-text-rs`
- **Source:** [`src/freehand/journal_text.py`](../src/freehand/journal_text.py)
- **Crate:** [`rust/journal-text-rs`](../rust/journal-text-rs), Python (`pyo3`): [`src/port.rs`](../rust/journal-text-rs/src/port.rs), [`cases.jsonl`](../rust/journal-text-rs/cases.jsonl), [`rust-anything.json`](../rust/journal-text-rs/rust-anything.json)
- **Recording:** 128 cases, 20.2 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `user_text`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 128/128 cases match

### `src/freehand/limits_policy.py` in `rust/limits-policy-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/limits-policy-rs`
- **Source:** [`src/freehand/limits_policy.py`](../src/freehand/limits_policy.py)
- **Crate:** [`rust/limits-policy-rs`](../rust/limits-policy-rs), Python (`pyo3`): [`src/port.rs`](../rust/limits-policy-rs/src/port.rs), [`cases.jsonl`](../rust/limits-policy-rs/cases.jsonl), [`rust-anything.json`](../rust/limits-policy-rs/rust-anything.json)
- **Recording:** 1640 cases, 379.8 KB
- **Original:** unchanged
- **Last diff:** 1640/1640 cases match, 2026-12-27
- **Last gate:** passed, 1640/1640 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `windows`, `account_match`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 1640/1640 cases match

### `src/freehand/modelmetadata.py` in `rust/modelmetadata-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/modelmetadata-rs`
- **Source:** [`src/freehand/modelmetadata.py`](../src/freehand/modelmetadata.py)
- **Crate:** [`rust/modelmetadata-rs`](../rust/modelmetadata-rs), Python (`pyo3`): [`src/port.rs`](../rust/modelmetadata-rs/src/port.rs), [`cases.jsonl`](../rust/modelmetadata-rs/cases.jsonl), [`rust-anything.json`](../rust/modelmetadata-rs/rust-anything.json)
- **Recording:** 708 cases, 106.0 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `clean`, `capabilities`, `build`, `effort_levels`, `clean_efforts`, `build_efforts`, `efforts`
- **Kept in the original:** `bundled_efforts`, `bundled`, `lookup`
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 708/708 cases match

### `src/freehand/runtime/auth_policy.py` in `rust/auth-policy-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/auth-policy-rs`
- **Source:** [`src/freehand/runtime/auth_policy.py`](../src/freehand/runtime/auth_policy.py)
- **Crate:** [`rust/auth-policy-rs`](../rust/auth-policy-rs), Python (`pyo3`): [`src/port.rs`](../rust/auth-policy-rs/src/port.rs), [`cases.jsonl`](../rust/auth-policy-rs/cases.jsonl), [`rust-anything.json`](../rust/auth-policy-rs/rust-anything.json)
- **Recording:** 1164 cases, 249.0 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `plan_signs`, `key_name`, `refresh_decision`, `terminal_refresh`, `token_metadata`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 1164/1164 cases match

### `src/freehand/runtime/bash_format.py` in `rust/bash-format-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/bash-format-rs`
- **Source:** [`src/freehand/runtime/bash_format.py`](../src/freehand/runtime/bash_format.py)
- **Crate:** [`rust/bash-format-rs`](../rust/bash-format-rs), Python (`pyo3`): [`src/port.rs`](../rust/bash-format-rs/src/port.rs), [`cases.jsonl`](../rust/bash-format-rs/cases.jsonl), [`rust-anything.json`](../rust/bash-format-rs/rust-anything.json)
- **Recording:** 276 cases, 56.0 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `truncate_middle`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 276/276 cases match

### `src/freehand/runtime/cache_points.py` in `rust/cache-points-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/cache-points-rs`
- **Source:** [`src/freehand/runtime/cache_points.py`](../src/freehand/runtime/cache_points.py)
- **Crate:** [`rust/cache-points-rs`](../rust/cache-points-rs), Python (`pyo3`): [`src/port.rs`](../rust/cache-points-rs/src/port.rs), [`cases.jsonl`](../rust/cache-points-rs/cases.jsonl), [`rust-anything.json`](../rust/cache-points-rs/rust-anything.json)
- **Recording:** 829 cases, 310.0 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `cache_points`, `mark_cache_points`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 829/829 cases match

### `src/freehand/runtime/oauth_policy.py` in `rust/oauth-policy-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/oauth-policy-rs`
- **Source:** [`src/freehand/runtime/oauth_policy.py`](../src/freehand/runtime/oauth_policy.py)
- **Crate:** [`rust/oauth-policy-rs`](../rust/oauth-policy-rs), Python (`pyo3`): [`src/port.rs`](../rust/oauth-policy-rs/src/port.rs), [`cases.jsonl`](../rust/oauth-policy-rs/cases.jsonl), [`rust-anything.json`](../rust/oauth-policy-rs/rust-anything.json)
- **Recording:** 378 cases, 94.1 KB
- **Original:** unchanged
- **Last diff:** 378/378 cases match, 2026-12-27
- **Last gate:** passed, 378/378 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `registration_client`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 378/378 cases match

### `src/freehand/runtime/other_requests.py` in `rust/other-requests-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/other-requests-rs`
- **Source:** [`src/freehand/runtime/other_requests.py`](../src/freehand/runtime/other_requests.py)
- **Crate:** [`rust/other-requests-rs`](../rust/other-requests-rs), Python (`pyo3`): [`src/port.rs`](../rust/other-requests-rs/src/port.rs), [`cases.jsonl`](../rust/other-requests-rs/cases.jsonl), [`rust-anything.json`](../rust/other-requests-rs/rust-anything.json)
- **Recording:** 1049 cases, 1.3 MB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `build_chat_request`, `anthropic_history`, `build_anthropic_request`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 1049/1049 cases match

### `src/freehand/runtime/provider_wire.py` in `rust/provider-wire-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/provider-wire-rs`
- **Source:** [`src/freehand/runtime/provider_wire.py`](../src/freehand/runtime/provider_wire.py)
- **Crate:** [`rust/provider-wire-rs`](../rust/provider-wire-rs), Python (`pyo3`): [`src/port.rs`](../rust/provider-wire-rs/src/port.rs), [`cases.jsonl`](../rust/provider-wire-rs/cases.jsonl), [`rust-anything.json`](../rust/provider-wire-rs/rust-anything.json)
- **Recording:** 187 cases, 21.2 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `sse_field`, `response_complete`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 187/187 cases match

### `src/freehand/runtime/responses_request.py` in `rust/responses-request-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/responses-request-rs`
- **Source:** [`src/freehand/runtime/responses_request.py`](../src/freehand/runtime/responses_request.py)
- **Crate:** [`rust/responses-request-rs`](../rust/responses-request-rs), Python (`pyo3`): [`src/port.rs`](../rust/responses-request-rs/src/port.rs), [`cases.jsonl`](../rust/responses-request-rs/cases.jsonl), [`rust-anything.json`](../rust/responses-request-rs/rust-anything.json)
- **Recording:** 758 cases, 574.1 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `build_response_request`, `deployment_name`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 758/758 cases match

### `src/freehand/runtime/tool_pairs.py` in `rust/tool-pairs-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/tool-pairs-rs`
- **Source:** [`src/freehand/runtime/tool_pairs.py`](../src/freehand/runtime/tool_pairs.py)
- **Crate:** [`rust/tool-pairs-rs`](../rust/tool-pairs-rs), Python (`pyo3`): [`src/port.rs`](../rust/tool-pairs-rs/src/port.rs), [`cases.jsonl`](../rust/tool-pairs-rs/cases.jsonl), [`rust-anything.json`](../rust/tool-pairs-rs/rust-anything.json)
- **Recording:** 188 cases, 37.8 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `unanswered_ids`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 188/188 cases match

### `src/freehand/runtime/websocket_policy.py` in `rust/websocket-policy-rs`

- **Status:** gate passed, switched on
- **Next step:** measure the speedup with `rust-anything report rust/websocket-policy-rs`
- **Source:** [`src/freehand/runtime/websocket_policy.py`](../src/freehand/runtime/websocket_policy.py)
- **Crate:** [`rust/websocket-policy-rs`](../rust/websocket-policy-rs), Python (`pyo3`): [`src/port.rs`](../rust/websocket-policy-rs/src/port.rs), [`cases.jsonl`](../rust/websocket-policy-rs/cases.jsonl), [`rust-anything.json`](../rust/websocket-policy-rs/rust-anything.json)
- **Recording:** 35 cases, 3.1 KB
- **Original:** unchanged
- **Last diff:** 35/35 cases match, 2026-12-27
- **Last gate:** passed, 35/35 cases match, 2026-12-27
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `upgrade_action`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 35/35 cases match

### `src/freehand/session_config.py` in `rust/session-config-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/session-config-rs`
- **Source:** [`src/freehand/session_config.py`](../src/freehand/session_config.py)
- **Crate:** [`rust/session-config-rs`](../rust/session-config-rs), Python (`pyo3`): [`src/port.rs`](../rust/session-config-rs/src/port.rs), [`cases.jsonl`](../rust/session-config-rs/cases.jsonl), [`rust-anything.json`](../rust/session-config-rs/rust-anything.json)
- **Recording:** 357 cases, 244.1 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `fit_effort`, `model_list`
- **Kept in the original:** `connection_config`, `profile_problem`
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 357/357 cases match

### `src/freehand/session_history.py` in `rust/session-history-rs`

- **Status:** gate passed in the log, switched on
- **Next step:** check it on this machine with `rust-anything gate rust/session-history-rs`
- **Source:** [`src/freehand/session_history.py`](../src/freehand/session_history.py)
- **Crate:** [`rust/session-history-rs`](../rust/session-history-rs), Python (`pyo3`): [`src/port.rs`](../rust/session-history-rs/src/port.rs), [`cases.jsonl`](../rust/session-history-rs/cases.jsonl), [`rust-anything.json`](../rust/session-history-rs/rust-anything.json)
- **Recording:** 518 cases, 57.2 KB
- **Original:** unchanged
- **Last diff:** not run
- **Last gate:** passed on 2026-12-27 in the log, not checked on this machine
- **Speed:** not measured (`rust-anything report` measures it)
- **In Rust:** `transcript_items`, `clip_title`, `first_user_title`, `journal_prefix`
- **Kept in the original:** -
- **Switched on:** yes
- **Last change:** 2026-12-27: switched on, 518/518 cases match

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
