# Migration decisions

## ADR-001: Rust backend, Tauri desktop, existing frontend
Status: accepted (2026-12-27)
Decision: Replace Python and Electron with Rust and Tauri. Preserve HTML/CSS/JS, appearance and web mode.
Consequences: Keep current UI assets and protocol; no rewrite to native widgets.

## ADR-002: Isolated incremental migration
Status: accepted migration direction (2026-12-27)
Decision: Use rust-anything in a distinct migration branch. Temporary bridges are scaffolding, not the final architecture. Keep working Python branch untouched.
Consequences: No production cutover before differential and integration gates. No real credentials or model calls in fixtures.

## ADR-003: Compatibility baseline
Status: proposed implementation contract
Decision: Preserve user configuration, session journals, auth behavior, CLI, HTTP/SSE, local Git graph, split panes, quotas, previews, and UI. Use normalized semantic comparisons only when deterministic evidence warrants it.

## ADR-004: WebSocket transport recovery boundary
Status: accepted native transport design
Decision: Share verified HTTPS origin/TLS and parser for the optional WebSocket upgrade, using tokio-tungstenite only for RFC6455 framing. Retry/fallback before response.create only; after sending, report ambiguity rather than replaying a model/tool turn. Never rotate accounts or automatically retry a plan limit. Preserve same-account affinity, bounded telemetry and cancellation.
Consequences: Mid-turn steering, proxy support and session-level retry/Workbench wiring are separate compatibility requirements, not claimed by the single-response transport test.
