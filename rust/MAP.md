# FreeHand Rust migration

Baseline: fe10a75e186c4c4c19b236ee928af6920ec041b4.
Goal: Rust runtime and Tauri shell, existing HTML/CSS/JS.
See DECISIONS.md and HANDOFF.md. Active original feature branch unchanged.

| Unit | Status | Evidence |
|---|---|---|
| Offline model metadata, pure logic | Done, switched on in lab | 708 exact + 332 held-out; gate passed |
| Catalog resource opening/cache/lookup (3 Python functions) | Open, retained until storage port | Existing tests pass |
| Git command path batching, pure logic | Done, switched on in lab | 156 exact + 149 held-out; gate passed |
| Git graph record parsing | Done, switched on in lab | 423 exact + 190 held-out; gate passed; all 14 condition outcomes |
| Git graph process I/O, state, query and snapshot fingerprint | Open | Existing behavior preserved; next migrate bounded read-only processes and state |
| Settings, sessions, journal storage | Open | No port |
| Runtime, tools, providers, auth, quotas | Open | No port |
| CLI, HTTP/SSE server, TUI and Workbench | Open | Original entry point only |
| Tauri desktop shell + packaging | Open | No port |
| Standalone app replay, obligations, and lift | Open | No app-wide replay or cutover |

The generated PORT_MAP measures analyzer-recognized units, not complete app coverage. Its progress is NOT the percentage of the entire migration. 10 callable functions use Rust under temporary PyO3 bridges. Python/Electron still run the app and will be removed only at final cutover. Tests cover desktop-independent logic; Windows platform branch was simulated, not run on Windows.
