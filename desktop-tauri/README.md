# Threadcrest Rust Preview (Tauri 2)

Separate, experimental desktop executable. The Tauri window opens the original
HTML/CSS/JS Workbench over an in-process, authenticated loopback Rust server.
The default offline mode does not invoke Electron, Python or real AI providers. Connected modes are explicit opt-in experiments; see the handoff and their approvals. No existing Threadcrest
installation, authentication, session store or default home directory is used.
The product name and app identifier remain separate; installation bundles are
disabled until production migration and visual/platform testing are complete.
The standalone preview verifier is Linux-only; packaging and local installation
accept Linux x86_64 only. The tooling rejects other hosts before starting or
modifying an installation. This does not restrict the stable Python/Electron app.

## Build on EndeavourOS / Arch Linux (Hyprland)

Install the Linux development prerequisites required by Tauri. See the
[official platform prerequisites](https://v2.tauri.app/start/prerequisites/#linux).
For this preview the relevant packages are GTK, WebKitGTK 4.1, the compiler
toolchain and pkg-config. The preview does not add a tray or bundler.

```bash
sudo pacman -Syu --needed base-devel pkgconf gtk3 webkit2gtk-4.1 librsvg openssl
# From the Threadcrest repository, on main:
rustup toolchain install 1.101.0 --profile minimal
cargo +1.101.0 build --locked --manifest-path desktop-tauri/Cargo.toml
./desktop-tauri/target/debug/freehand-tauri-fixture --version
```

Under Hyprland, launch normally (GTK selects the available display backend), or
explicitly select Wayland with `GDK_BACKEND=wayland`. If needed, X11 is a separate
diagnostic option when XWayland is running. These are GTK settings, not Electron
Ozone arguments. Wayland has not yet been physically verified in this project.

```bash
# Test a disposable conversation and the two fictional quota rings:
GDK_BACKEND=wayland ./desktop-tauri/target/debug/freehand-tauri-fixture --demo-quota

# Test persistence in a separate, new/owner-only preview directory:
./desktop-tauri/target/debug/freehand-tauri-fixture --lab "$HOME/.local/share/freehand-rust-preview"

# Headless tests of the executable itself (no GTK window):
./desktop-tauri/target/debug/freehand-tauri-fixture --headless-check
./desktop-tauri/target/debug/freehand-tauri-fixture --demo-quota --headless-check

# Test, build, then smoke-load a separate Tauri window on an available display:
bash desktop-tauri/verify-preview.sh --require-window
```

No argument creates a private temporary writable offline session lab. Additional
explicit modes are listed by `--help`: read-only sample, supplied read-only
session snapshot, persistent marked lab, synthetic loopback agent peer and
synthetic quota fixture. The quota demo shows TEST and sample values, not the
user's remaining plan. The offline composer replies deterministically, not
using an AI model. Modes with persisted state require new or owner-only
directories and reject symlink roots. No provider credentials or live inference.

## Preview security and lifecycle

- Random bearer/ticket from the native loopback server; exactly its origin can
  navigate. No remote navigation, pop-up windows, WebView permission prompts or
  exposed IPC commands. The preview uses a separate private temporary WebView
  profile, deleted when possible at exit. It manages the backend for the full
  app lifetime and signals shutdown when the actual application exits.
- The only self-child dispatch accepts the existing synthetic quota RPC peer;
  this dispatch happens before initializing GTK. The executable headless demo
  therefore verifies that the packaged backend can run the quota child itself.
- The smoke flag exits with failure if the expected preview document did not
  finish loading by the deadline. Page load alone does not prove that all
  interaction or rendering is correct.

## Verified Linux build

Debian 13 lab, Linux x86-64, Rust 1.101.0, Tauri 2.13.1, Wry 0.58.2.
Downloaded the distribution-signed development packages into an isolated
sysroot (GTK 3.24.49, GLib 2.84.4, WebKitGTK 2.54.3, libsoup 3.6.5) and set
`PKG_CONFIG_LIBDIR` and `PKG_CONFIG_SYSROOT_DIR` to that directory. No system
package installation or user machine changes were needed. Cargo check, build,
strict Clippy (all targets), launcher tests and headless checks passed.
The dynamically linked executable resolves against the lab's existing system
libraries; no dynamic Python library is linked.

The cloud lab denies Unix-domain display sockets; an isolated authenticated
Xvfb trial could not establish its display listeners even with the permitted
execution attempt. Therefore **no actual Tauri window, Wayland rendering,
visual screenshot or physical mouse/keyboard interaction was verified** here.
Use the smoke command locally and confirm the UI visually. The headless smoke
does not require or simulate a graphical display. No claim of production
cutover or feature-complete replacement.

### Test the native Workbench composer over a local TLS peer

From this migration checkout, build the preview and run its disposable developer
test harness:

```sh
cargo build --locked --manifest-path desktop-tauri/Cargo.toml
GDK_BACKEND=wayland python3 desktop-tauri/preview-ws.py
```

Requires Python 3 and OpenSSL only for the **synthetic peer**. The desktop,
Workbench server and agent loop themselves are Rust. The harness starts a
numeric-loopback TLS endpoint with an ephemeral CA, creates a temporary marked
session lab, and opens the distinct Tauri preview; no real provider, subscription,
project or credential is touched. Send a message; during the simulated reply
send another with Enter (steer) or Ctrl+Enter (queue). Type "herramienta" to
exercise the deterministic echo tool. The final output becomes visible when the
round completes; production token-by-token streaming is still pending.

For a display-free actual native HTTP self-test, build the native binary and run
`python3 desktop-tauri/preview-ws.py --self-test`. An already running synthetic
TLS peer can instead be supplied via explicit `--ws-fixture DIR SPEC_JSON`.

### Open a real repository's Git history (read-only preview)

From the migration checkout:

```sh
cargo build --locked --manifest-path desktop-tauri/Cargo.toml
GDK_BACKEND=wayland ./desktop-tauri/target/debug/freehand-tauri-fixture --git-workspace "$PWD"
```

The argument explicitly approves one ordinary Git repository directory. The
preview creates a separate disposable session lab and opens a Git History
conversation. Use the Git tab in the side panel or the branch chip to open
the graph. Commit details and pagination are local reads only, with no model
or network calls. Linked worktrees, external object alternates, metadata
symlinks and config redirects are deliberately unsupported in this mode.
No repository edits or production authentication. No graphical run was
verified in the cloud.

### Persistent native projects and conversations

With a new private directory separate from all approved project folders:

```sh
cargo build --locked --manifest-path desktop-tauri/Cargo.toml
mkdir -p -m 700 "$HOME/.local/share/freehand-rust-preview"
GDK_BACKEND=wayland ./desktop-tauri/target/debug/freehand-tauri-fixture \
  --projects "$HOME/.local/share/freehand-rust-preview" "$PWD"
```

Pass additional explicit project directories as separate arguments after
`"$PWD"`. In the sidebar's Add project dialog, choose an approved folder;
create conversations, send deterministic offline sample messages, rename,
pin, archive or restore from Trash. The existing Git pane shows read-only
history in any approved ordinary Git repository. Relaunch with the same
private lab and approved paths to reopen those conversations. Do not point
the marked lab at the original Threadcrest data or any project directory.
No real provider, inference, project edits or permanent deletion. The
actual native entry point was tested from Tauri; graphical Wayland
interaction still requires a local test.

With the same persistent `--projects` command, open Settings → Models to add
synthetic accounts and connection profiles, select a default model and
reasoning effort, and switch models in the conversation composer. The model
list comes from the bundled offline catalog, not a provider discovery call.
Profiles can reference test accounts and you may save model IDs without
connecting a real subscription. General and Appearance preferences also
persist. Existing conversations retain their snapshots across restart and
profile editing/removal. There are no password/API-key or sign-in forms in the
native offline Models page. Real model calls, actual account login and quota
are not enabled in this mode.

The same `--projects` mode now supports the read-only Files Workbench,
composer file searches and user raster picture attachments. Open a
conversation bound to an approved project before using Files. Text,
CSV/TSV and raster previews are bounded; PDF/office downloads are allowed
without rendering, and HTML/SVG preview as text. Images attached to a
conversation stay in its isolated lab folder and reload with history.
No external image URLs, project writes or model requests are made.

### Original configuration preflight

`freehand-tauri-fixture --inspect-config ABSOLUTE_PRIVATE_HOME APPROVED_HTTPS_ORIGIN [CONNECTION_ID]`
performs the same read-only Unix preflight as the native CLI before any GUI or
network initialization. It does not start an agent, log in, read ambient HOME
or write account settings. Output contains only route metadata; existing
preview launch modes are unchanged. Test with synthetic copies only. Actual
production provider dispatch and graphical cutover are not yet enabled.

### Checkpoint 33: pinned text mode

The native desktop now shares the same Rust bound text actor as the loopback
CLI. The manual opt-in launch syntax is:

`freehand-tauri-fixture --connected-text STATE AUTH APPROVED_HTTPS_ORIGIN CONNECTION_ID_OR_DASH --operator-approved-live`

The mode is experimental: it is not a replacement for a production application.
The conversation and original auth directories must already exist, be private,
absolute and separate. The selected model and account are fixed for the
lifetime of the application and conversation store. The service label warns
that text messages may consume quota. No inference, login, refresh or account
access happens as part of a default preview launch. No tools, workspace,
attachments or queued turns are implemented in connected text mode. Electron and the existing launcher remain untouched. The separate
`--bound-fixture STATE AUTH SPEC_JSON --headless-check` mode is restricted to
marked synthetic accounts and TLS loopback peers; a live launch explicitly
rejects `--headless-check`. See the native README for the fixture specification.

Checkpoint 34: the same connected-text Tauri mode now displays protected
incremental assistant text, clears cancelled previews, and keeps the original
Responses session affinity across restart. A complete response is committed
only once; a failed or lost response is never automatically resent. The
connected runtime remains text-only with explicit launch approval. The
native terminal client uses exactly the same Workbench actor; see the native
README for its invocation and synthetic tests.

### Checkpoint 35: approved file workspace

The native desktop now accepts the explicit opt-in mode:

    --connected-workspace STATE AUTH ROOT APPROVED_ORIGIN CONNECTION_OR_DASH --operator-approved-live --operator-approved-workspace

The root must already be absolute and private; state/auth/root are disjoint.
Only bounded text-file operations are exposed to the model, no shell. The
tool is the same actor used by the native terminal with durable checkpoints
and pinned provider credentials. The synthetic --bound-workspace-fixture
STATE AUTH MARKED_ROOT SPEC_JSON --headless-check verifies the actual Tauri
entry point with a marked local TLS peer and synthetic root. The live mode
cannot be launched with the automated headless-check flag. See the native
README for limits and the shell isolation test restriction.

### Personal ChatGPT plan quota

Connected text/workspace previews accept the optional trailing arguments
`--operator-approved-quota ABS_CODEX ABS_CODEX_HOME` in addition to their existing
explicit live/workspace consent flags. Choose the trusted native Codex executable
and its separate private, already-signed-in account directory. The current
Workbench rings consume verified same-email personal-plan windows from Codex's
account-only RPCs (no model call). Invalid/ambiguous account identity or missing
limits remain unavailable. Without these arguments there is no live quota probe.
Headless mode continues to reject all connected modes. See the native README for
the status command and limitations. Native account commands are described below; a separate native graphical account manager is described below.

### Native account commands

The Tauri preview executable also exposes `--accounts-native ABS_AUTH`,
`--login-native ABS_AUTH --operator-approved-oauth --new-account`,
`--login-native ABS_AUTH --operator-approved-oauth --account SUBJECT`,
`--select-native ABS_AUTH --operator-approved-oauth SUBJECT`, and
`--logout-native ABS_AUTH --operator-approved-oauth SUBJECT`.
These call the same native Rust account flow as the terminal executable, before
initializing the graphical Workbench. They are explicit operator actions, not
automatic login on startup. On Linux the login command opens the default
system browser; select the correct ChatGPT account and consent there.
The signed local TLS tests use generated RSA keys; no real account has been
accessed. A standalone graphical account manager is described below; in-session settings integration
remains pending. See the native README for limits.

### Graphical account manager

```sh
freehand-tauri-fixture --account-manager /absolute/private/freehand --operator-approved-oauth
```

This is a first-run/account-selection window, before starting a bound agent.
The normal account controls use the native authentication implementation and
the shared Workbench visual tokens. Add or sign in again through the system
browser, select the account for the next launch, cancel pending sign-in or
explicitly confirm sign-out. It does not silently switch existing connected
sessions or modify connection profiles. Close the manager to launch a
connected preview separately. No actual model or provider call is made at
startup. The real Tauri executable's synthetic manager can be checked in
headless mode; the explicit live manager deliberately refuses headless mode.

### Native API-key preview

Explicit API-key modes are separate from ChatGPT plan mode and may incur
provider charges if a prompt is submitted. They use the same pinned actor as
the native terminal, with no inference at startup.

    freehand-tauri-fixture --api-key-text ABS_STATE ABS_AUTH APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-api-key
    freehand-tauri-fixture --api-key-workspace ABS_STATE ABS_AUTH ABS_ROOT APPROVED_ORIGIN CONNECTION_OR_- --operator-approved-api-key --operator-approved-workspace

Choose a saved API-key connection and the exact approved HTTPS origin.
ChatGPT plan modes refuse these connections. No ambient key or automatic
account switching, arbitrary shell or client-provided filesystem scope.
Production-like modes cannot use the fixture-only headless check. Native
API-key workspace tests use the marked TLS fixture and actual Tauri binary;
no real provider calls. Physical GUI/Wayland and installed-app cutover still
require verification.

### Accounts while connected (checkpoint 43)

Open **Connections → Manage accounts and next connection** (Ctrl+Shift+A).
The account window is separate from Workbench and only opens when all turns
are idle. Its close cancels a pending login and releases the paused actor
after the manager finishes. Existing conversations remain bound to their
original route. A saved profile can be selected under the same approved
origin/authentication kind; enter an existing empty owner-only directory
(e.g. create one in your own shell with `mkdir -m 700 "$HOME/.freehand-rust-other"`).
Prepare the launch and copy its command. Close the old app before launching
the new connection. The command includes `--expect-route`, checked against
the actual resolved route at startup, so a changed account/model is refused
rather than silently selected. The previous conversations remain on disk.

This is an actual native menu and isolated manager implementation, not a
claim of physical Wayland GUI validation. Automatic relaunch within the
application, full safe shell and installed-package testing remain open.

### Isolated Bash opt-in (checkpoint 44)

On a permitted Linux desktop, build the locked Tauri executable and run
`freehand-tauri-fixture --sandbox-check --operator-approved-sandbox`
first. This is the same real isolation test as the native CLI and does
not use a provider, project or actual account. The existing preview
remains offline / text-only / file-only unless explicitly requested.

```sh
freehand-tauri-fixture --connected-shell ABS_STATE ABS_AUTH ABS_PROJECT APPROVED_ORIGIN CONNECTION_OR_- \
  --operator-approved-live --operator-approved-workspace --operator-approved-sandbox
```

For a selected saved API-key profile, use `--api-key-shell` and
`--operator-approved-api-key` instead of live plan approval.
ChatGPT mode accepts the existing explicit `--operator-approved-quota
ABS_CODEX ABS_CODEX_HOME` suffix. The connected account menu preserves the
shell capability in the next-launch planner. See the native README for
requirements, no-network and timeout limits, and the required real target
host isolation self-test. No unsandboxed fallback. Real Wayland package
and successful target-host execution remain unverified.

## Independent native candidate and target-host acceptance

The Python/Electron desktop remains the default until safe production parity
is demonstrated. The **Native preview candidate** GitHub Actions job
builds locked Rust 1.101.0 Linux x86_64 release binaries, executes the offline
contracts and virtual X11 smoke, packages them, and verifies a disposable
local installation. It uploads an artifact only; it never publishes a release.

Build the same candidate locally after installing the documented prerequisites:

```bash
cargo +1.101.0 build --locked --release --manifest-path rust/freehand-native/Cargo.toml
cargo +1.101.0 build --locked --release --manifest-path desktop-tauri/Cargo.toml
uv sync --locked --extra dev
uv run --no-sync python desktop-tauri/run-native-contracts.py \
  --native-bin rust/freehand-native/target/release/freehand-native \
  --desktop-bin desktop-tauri/target/release/freehand-tauri-fixture
uv run --no-sync python desktop-tauri/package-native.py \
  --native-bin rust/freehand-native/target/release/freehand-native \
  --desktop-bin desktop-tauri/target/release/freehand-tauri-fixture \
  --output-dir /tmp/threadcrest-native-candidate
```

When receiving a trusted candidate, verify the external SHA-256 before
extracting, then run `bash install-local.sh` from its archive directory
as the normal desktop user. The installer verifies the payload, matching
versions and both real offline startup checks. A separate **Threadcrest
Native Preview** launcher opens a private offline lab under
`~/.local/share/threadcrest-native-preview`. The command aliases are
`threadcrest-native-preview` and `threadcrest-native-cli`. Your stable
Threadcrest application and `~/.freehand` sessions are not modified.

On EndeavourOS with Hyprland, explicitly verify the actual native window and
sandbox using the installer-supplied verifier:

```bash
GDK_BACKEND=wayland bash "$HOME/.local/opt/threadcrest-native-preview/0.3.0/verify-local.sh" \
  --binary "$HOME/.local/bin/threadcrest-native-preview" --require-window --require-sandbox
```

This uses disposable synthetic data, no real provider, no legacy session store.
The real namespace self-test must pass before attempting connected Bash.
The Xvfb validation is not a physical Wayland test or proof of namespace
confinement. A failure must not be worked around by weakening the sandbox.

### Concrete production gaps before default cutover

- [ ] Verify the locked optimized build, independent installation, upgrade and
      physical Wayland interaction; include actual keyboard, drag, scroll,
      notifications, file/terminal and window lifecycle.
- [ ] Real host Bubblewrap namespace self-test; isolated Bash is networkless
      and cannot run arbitrary host or detached services. Design safe networked
      build delegation and full interactive terminal parity separately.
- [ ] Finish existing conversation history migration with the explicit Linux
      detached-snapshot CLI adoption path documented in
      [native runtime README](../rust/freehand-native/README.md#explicit-offline-history-adoption-linux).
      It imports finalized plain-text pairs into fresh offline state only,
      without credentials or provider bindings. Tool-bearing and image history,
      original timestamps, model settings, draft migration, and user-facing
      adoption UI remain open; never overwrite original sessions.
- [ ] Complete account/provider workflow (automatic checked relaunch, broader
      provider/gateway coverage, account/model switching and full UI parity).
      Current live routes are opt-in, origin/model/account-bound and tested
      with synthetic peers; no live subscription proof.
- [ ] Complete integrated PTY, MCP, project slash commands, rich image/file
      submission, and Git write/worktree actions; native graph is currently
      read-only and linked worktrees remain unsupported. Native ACP lacks
      session/list, images, MCP, client FS/terminal delegation and model
      selection. Keep using the stable implementation for unsupported actions.
- [ ] Verify cancellation/restart and storage parity against real-shaped
      private fixtures, then agree explicitly before switching the default
      launcher or removing the stable backend. No silent fallback to a less
      constrained runtime.
