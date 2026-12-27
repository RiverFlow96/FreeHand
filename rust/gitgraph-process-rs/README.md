# Read-only Git process adapter

This is a manually ported, side-effecting Rust module. The pure graph state and record functions use Rust Anything's generated bridge and differential gates. Automatically generated arbitrary process arguments are not safe or reproducible, so this module instead runs independent integration comparisons on synthetic local Git repositories and Rust process contract tests. No Rust Anything unit gate is claimed for this crate.

- The exact graph command families are allowlisted, with fixed read-only options.
- Inherited Git-specific environment variables are cleared. Network protocols, prompts, lazy fetch, replacement objects, hooks, fsmonitor and signature lookup are disabled as in the original.
- Stdout is bounded to 4 MiB plus one byte; a 10 s deadline covers reading and waiting. The process is killed on error or timeout. Tokio avoids leaving a blocked reader thread.
- Stdin is a private temporary file. No shell runs in production.
- Error messages are preserved and the Python adapter still maps them to HTTP 409.
- The standalone Rust API does not depend on Python. The optional ABI3 bridge is temporary.

```sh
cargo test --locked --manifest-path rust/gitgraph-process-rs/Cargo.toml
cargo clippy --locked --all-targets --manifest-path rust/gitgraph-process-rs/Cargo.toml -- -D warnings
python rust/gitgraph-process-rs/build_bridge.py
RUST_ANYTHING_MODE=new pytest -q tests/test_gitgraph.py tests/test_gitgraph_process.py
```

Linux integration was verified, not native Windows/macOS. The Unix bridge preserves filesystem paths as bytes. The Windows bridge supports normal Unicode paths; Windows packaging/testing remains required. `RUST_ANYTHING_UNIT_GITGRAPH_PROCESS=original` or `RUST_ANYTHING_MODE=old` retains the existing process implementation during transition.
