# FreeHand upstream integration: 2027-01-01

Threadcrest remains the distribution and update origin. This is a targeted backport of upstream fixes from
FreeHand 0.2.2 Preview and subsequent upstream main through a29b775, not a wholesale merge or a new release.

## Landed backports

- Astra 6.3 fixed instruction caching (#1203): automatic only for the exact model at official OpenAI Responses,
  excluding gateways, Persistent and compaction. Applied after request shaping to keep the Python and Rust paths
  consistent and the transcript unchanged. No claim about actual subscription savings.
- Recovery (#685, #623): save calls and results durably before continuing, preserve provisional transcript edits,
  and avoid repairing another process's active session.
- Context and retry handling (#1210, #1259, #1281): distinguish HTTP payload limits from context exhaustion, avoid
  executing incomplete tool output, and stop retrying known context-overflow failures.
- Snapshots and rewind (#1098, #1200, #641642c): bounded file snapshots, preservation of ignored files,
  expired snapshot housekeeping, and scoped rewind previews.
- Security (#1255, #1296, #1325, #1388): safe local file handling, TLS restrictions, exact provider-domain matches
  in Python and Rust, allowlisted file editors and updated tar, minimatch and js-yaml lock entries.
- Authentication and CLI (#1202, #1274, #1436): concurrent auth writes, saved login confirmation and explicit
  failure for unknown resume selectors.

## Intentional boundaries

No Microsoft/PyPI auto-install was enabled. Threadcrest session tasks, partner tracking, TODO drafts and split
panels remain in place; no model invocation or account changes are needed to install these source changes.
The remaining upstream UI, localization, update and runtime changes require separate integration and regression
checks before the upstream merge is complete. Do not treat this backport as an upstream release or a Rust cutover.
