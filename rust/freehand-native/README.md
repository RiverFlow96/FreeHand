# Freehand native migration checkpoint

This is an **offline, read-only fixture**, not the replacement for `freehand`.
It runs the existing Workbench HTML/CSS/JS from embedded assets on a random
IPv4 loopback port, with a synthetic conversation and the previously gated
Rust session-history functions. No Python process or libpython is needed by
the resulting native executable. The existing installed Freehand continues
to operate unchanged.

```sh
cargo build --locked --manifest-path rust/freehand-native/Cargo.toml
rust/freehand-native/target/debug/freehand-native --version
printf '%s\n' '{"items":[{"role":"user","content":"Example"}]}' |
  rust/freehand-native/target/debug/freehand-native inspect-history
rust/freehand-native/target/debug/freehand-native web-fixture
```

Open the address printed by the last command on the same machine. Ctrl+C
stops the server. The startup token is private to this process; don't share
the URL. The fixture does not access accounts, real sessions, user files or
providers. The original UI may present unavailable actions; the fixture
answers 501 rather than pretending they work. Drafts are not saved by it.
`inspect-history` accepts UTF-8 JSON on stdin (max 64 MB); it does not
read from the user's session directories.

Implemented: exact static assets, loopback HTTP, Host/Origin and bearer
checks, scoped and expiring tickets, ping, synthetic state/history, empty
model/command lists, and an SSE hello plus heartbeat. Path traversal and
all mutations are rejected. The native process uses Axum/Tokio HTTP rather
than hand-written HTTP parsing.

```sh
cargo test --locked --manifest-path rust/freehand-native/Cargo.toml
cargo clippy --locked --manifest-path rust/freehand-native/Cargo.toml -- -D warnings
python rust/freehand-native/tests/contract.py
```

The independent Python test runner is only test tooling; it starts the
compiled binary with an empty PATH and isolated HOME. The browser frontend
VM regression tests remain separate. Actual model execution, real session
discovery, workspace actions, provider/auth/quota and full production/API
compatibility are still pending. The native Rust CLI isn't installed over
the original CLI.
