#!/usr/bin/env bash
# Verify a compiled, independent Threadcrest native preview with disposable local state.
set -euo pipefail
# This verifier requires Linux GTK/WebKitGTK and GNU utilities, not a foreign shell.
if [[ "$(uname -s)" != Linux ]]; then
    echo "Native preview verification currently supports Linux only." >&2; exit 2
fi
script_dir="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
require_window=false
require_sandbox=false
binary=""
while (( $# )); do
    case "$1" in
        --require-window) require_window=true ;;
        --require-sandbox) require_sandbox=true ;;
        --binary)
            if (( $# < 2 )); then echo "Missing --binary path" >&2; exit 2; fi
            binary="$(realpath -- "$2")"; shift ;;
        *) echo "Usage: bash desktop-tauri/verify-preview.sh [--binary EXE] [--require-window] [--require-sandbox]" >&2; exit 2 ;;
    esac
    shift
done
cd -- "$script_dir"
if [[ -z "$binary" ]]; then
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
fi
[[ -f "$binary" && -x "$binary" ]] || { echo "Native desktop executable unavailable." >&2; exit 1; }
scratch="$(mktemp -d -t threadcrest-native-smoke.XXXXXXXX)"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -m 700 -- "$scratch/home" "$scratch/config" "$scratch/data" "$scratch/cache" "$scratch/tmp"
# Never inherit user credentials, proxies, Codex settings, or session homes.
clean=(env -i "HOME=$scratch/home" "XDG_CONFIG_HOME=$scratch/config" "XDG_DATA_HOME=$scratch/data"
    "XDG_CACHE_HOME=$scratch/cache" "TMPDIR=$scratch/tmp" "LANG=C.UTF-8"
    "PATH=/usr/bin:/bin" "FREEHAND_HOME=$scratch/home")
if [[ -n "${FREEHAND_TAURI_LIBS:-}" ]]; then clean+=("LD_LIBRARY_PATH=$FREEHAND_TAURI_LIBS"); fi
version="$("${clean[@]}" "$binary" --version)"
[[ "$version" == "Threadcrest Rust preview "* ]] || { echo "Unexpected native desktop identity." >&2; exit 1; }
echo "$version"
"${clean[@]}" "$binary" --headless-check
"${clean[@]}" "$binary" --demo-quota --headless-check
if $require_sandbox; then
    "${clean[@]}" "$binary" --sandbox-check --operator-approved-sandbox
    echo "Native namespace self-test passed on this host."
else
    echo "Native namespace self-test not attempted (use --require-sandbox on a permitted host)."
fi
if [[ -z "${DISPLAY:-}" && -z "${WAYLAND_DISPLAY:-}" && -z "${WAYLAND_SOCKET:-}" ]]; then
    echo "Native offline startup tests passed. No graphical display: window test not run."
    if $require_window; then exit 1; fi
    exit 0
fi
display=()
for variable in DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XDG_RUNTIME_DIR XAUTHORITY GDK_BACKEND; do
    if [[ "${!variable+x}" == x ]]; then display+=("$variable=${!variable}"); fi
done
if ! "${clean[@]}" "${display[@]}" timeout 25 "$binary" --smoke-exit-ms 8000 >"$scratch/smoke.log" 2>&1; then
    echo "The desktop smoke test failed; no completion marker was accepted." >&2
    exit 1
fi
grep -Fqx "Threadcrest preview page loaded" "$scratch/smoke.log" || {
    echo "The Workbench did not report a completed page load." >&2; exit 1;
}
echo "Tauri window loaded successfully. This does not exercise all graphical interactions."
