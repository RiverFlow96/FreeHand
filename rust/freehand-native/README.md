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

## Read-only session snapshots (checkpoint 7)

The separate web-sessions command accepts an **explicit copy** of a FreeHand
sessions directory. It never discovers a user's home or default data store.
Keep the copied snapshot private; it may contain conversation text and logs.
There is no live session writer, provider connection, config or credential
reader, and no command execution.

    rust/freehand-native/target/debug/freehand-native web-sessions /path/to/test/sessions

Reads session metadata, message timestamps, transcript titles, user/assistant
journal entries, queued messages, context changes, common tool entries and
their session-local outputs, rewinds, and numbered images. Implements
recent/older and sent-message history cursors on the original on-disk schema.
Archived and pinned sessions, project groups and first-page limits are
supported. Recorded project paths are **labels only** (shown as unavailable);
the reader never probes or opens a workspace path. The metadata list is a
startup snapshot; the reader ignores incomplete trailing JSONL records.
The real settings, models, provider state, live streams, draft writes,
workbench mutations, arbitrary file previews, and some clipped legacy tool
argument restoration are still not implemented. A clipped legacy tool
argument that cannot be represented is explicitly refused, not silently
misrepresented. The fixture and Tauri prototype remain separate.

Session directories, subdirectories and regular files are opened using
directory capabilities and no-follow operations; bytes/entry counts are
bounded and there is no arbitrary path read endpoint. Authenticated
session-specific image and SSE tickets cannot access other sessions or the
host filesystem. Tests use an empty PATH and isolated HOME and assert that
the snapshot was not modified.

    uv sync --locked --extra dev
    RUST_ANYTHING_MODE=old .venv/bin/python rust/freehand-native/tests/session_contract.py

This differential suite checks the native results against the original
Python reader, including seeded multi-turn rewind cases and pagination.
