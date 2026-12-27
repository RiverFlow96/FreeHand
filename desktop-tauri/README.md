# Tauri desktop migration prototype

Experimental Tauri 2 shell for the offline native migration fixture. It
launches the Rust loopback server in-process and opens the **unchanged**
Workbench frontend. It does not invoke Electron, Python, real AI
providers, or the installed Freehand CLI. It uses a separate app identifier
and has no IPC commands or remote capabilities. Navigation is restricted
to the exact server origin. The existing Electron application is untouched.

On a system with the Tauri 2 platform development dependencies (on Linux:
GTK 3, GLib/GIO, WebKitGTK 4.1 and their development headers/libraries):

```sh
cargo run --locked --manifest-path desktop-tauri/Cargo.toml
```

Current verification: dependency resolution and Cargo metadata succeeded.
The native server compiled and passed its independent contract tests.
**The desktop shell has not compiled or opened in the cloud laboratory**:
pkg-config cannot find GLib/GIO development metadata; GTK/WebKitGTK
development packages are also absent. No Wayland, Windows or macOS native
window/package verification yet. Packaging is disabled during the prototype.
No production cutover until the actual app is ported and the desktop
integration and platform tests pass.
