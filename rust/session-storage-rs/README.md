# Native atomic settings and session-configuration storage

This is a manually ported I/O module: arbitrary generated file writes would not be safe or reproducible. Instead, Rust tests exercise private temporary directories, failed replacements, real concurrent readers/writers, and exact on-disk bytes. Python integration tests verify the existing settings lock and concurrent independent settings updates. No Rust Anything unit gate is claimed for this side-effecting crate.

The pure config model-list and reasoning-effort helpers are separately gated by Rust Anything. During the bridge phase Python still performs the original JSON serialization, including indent, Unicode, key order, big integers and platform newline convention. Rust writes a securely created temporary file in the target directory, flushes it with sync_all, and performs atomic replacement. The previous file remains on failure. Temporary files are cleaned automatically; on Unix the replacement is private mode 0600. The Windows sharing-violation retry follows the original 40 × 25 ms behavior, but only Linux has been tested.

No auth-store or transcript-journal format is changed. The existing Python settings lock remains in control. The standalone Rust library has no Python dependency by default; the optional ABI3 bridge is temporary.

```sh
cargo test --locked --manifest-path rust/session-storage-rs/Cargo.toml
cargo clippy --locked --all-targets --manifest-path rust/session-storage-rs/Cargo.toml -- -D warnings
python rust/session-storage-rs/build_bridge.py
RUST_ANYTHING_MODE=new pytest -q tests/test_session_storage_native.py
```

During migration, `RUST_ANYTHING_UNIT_SESSION_STORAGE=original` or `RUST_ANYTHING_MODE=old` selects the original writer.
