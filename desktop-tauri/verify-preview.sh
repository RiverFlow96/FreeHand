#!/usr/bin/env bash
# Compile the explicitly offline Rust/Tauri preview and verify its startup.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")"
require_window=false
case "${1:-}" in
    "") ;;
    --require-window) require_window=true ;;
    *) echo "Usage: bash desktop-tauri/verify-preview.sh [--require-window]" >&2; exit 2 ;;
esac
if (( $# > 1 )); then exit 2; fi
for pkg in gtk+-3.0 glib-2.0 webkit2gtk-4.1; do
    if ! pkg-config --exists "$pkg"; then
        echo "Missing development dependency: $pkg. See desktop-tauri/README.md." >&2
        exit 1
    fi
done
target="$(realpath -m -- "${CARGO_TARGET_DIR:-$PWD/target}")"
cargo test --locked --target-dir "$target" -- --test-threads=1
cargo build --locked --target-dir "$target"
binary="$target/debug/freehand-tauri-fixture"
"$binary" --version
"$binary" --headless-check
"$binary" --demo-quota --headless-check
if [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" && -z "${WAYLAND_SOCKET:-}" ]]; then
    echo "Build and native startup-mode tests passed. No graphical display: window test not run."
    if $require_window; then exit 1; fi
    exit 0
fi
scratch="$(mktemp -d -t freehand-tauri-smoke.XXXXXXXX)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -m 700 -- "$scratch/config" "$scratch/data" "$scratch/cache"
# Keep the display's XDG_RUNTIME_DIR/XAUTHORITY; isolate app configuration.
XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data" XDG_CACHE_HOME="$scratch/cache" \
    timeout 25 "$binary" --smoke-exit-ms 8000 >"$scratch/smoke.log" 2>&1 || {
        cat "$scratch/smoke.log" >&2
        echo "The desktop smoke test failed." >&2
        exit 1
    }
cat "$scratch/smoke.log"
grep -Fq "FreeHand preview page loaded" "$scratch/smoke.log" || {
    echo "The Workbench did not report a completed page load." >&2
    exit 1
}
echo "Tauri window loaded successfully. This does not exercise all graphical interactions."
