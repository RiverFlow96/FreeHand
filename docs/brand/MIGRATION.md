# Threadcrest branding and compatibility

Threadcrest is an independent identity for the fork of Microsoft FreeHand. The approved mark depicts two interlocked hexagonal threads forming a compact woven crest; the palette is deep navy, teal and violet. The welcome and startup animations use the same timings and choreography as the former app: trace the mark, move it left, wipe in the wordmark, then fly into the sidebar. Click and keyboard skipping and reduced-motion behavior remain.

## Public names

- Product and window title: Threadcrest.
- Distribution: `threadcrest-ai` (from the fork's Git repository; no PyPI publication is claimed).
- Command: `threadcrest`; compatibility alias: `freehand`.
- Electron app ID: `io.github.riverflow96.threadcrest`; native preview ID: `io.github.riverflow96.threadcrest.preview`.
- Desktop package name: `threadcrest-desktop`.

The canonical GitHub repository is RiverFlow96/Threadcrest. Electron and CLI update URLs point at the fork, and CLI source installation pins main. The old GitHub repository URL may redirect; new tooling should use the canonical URL. PyPI publishing is disabled until the owner has an independently verified publishing arrangement.

## Intentionally retained internal identifiers

Python imports, Rust crate and development fixture binary names, WebSocket/API contracts, JS compatibility globals, `FREEHAND_*` environment variables, and the `~/.freehand` state directory are retained. The desktop checks for an existing legacy Electron profile; it does not copy files. Do not run upstream and fork simultaneously against the same active profile. Finish tasks first and retain backups before upgrading.

Provider account credentials, OAuth identifiers, session IDs and data formats are unchanged. Nothing in the brand migration copies, reveals or exports credentials.

## Attribution

The original MIT license and third-party notices are retained unmodified. The custom logo geometry is original to this fork. The wordmark and tagline use outlined DejaVu Sans lettering; its font notices are in [wordmark-font-license.txt](wordmark-font-license.txt). No additional runtime font dependency is introduced.

## Stable desktop update and source version 0.3.0

The default packaged application continues to be Python/Electron. Native Rust/Tauri is an explicitly launched preview, not a replacement for the stable desktop or its data. Version 0.3.0 distinguishes the new branded source from 0.2.0 installations; it does not imply that any release artifacts have been built, signed or published.

On a Linux checkout previously named FreeHand-custom, finish active tasks, then update and test:

```bash
git remote set-url origin https://github.com/RiverFlow96/Threadcrest.git
git fetch origin
git switch main
git pull --ff-only
uv sync --locked --extra dev
uv run threadcrest --version
cd desktop
npm ci --prefer-offline
npm run app -- --linux
```

Run the newly built desktop executable from `desktop/dist/linux-unpacked/` with a disposable profile first, then verify the regular session/profile and the Wayland launcher before replacing the old desktop entry. The `~/.freehand` home is retained. Do not remove the previous working binary/launcher before the new build has been verified, and never delete the session store as part of a name change.

The desktop sidebar header has a **Check for updates** button. In a source checkout it checks the current branch
against the canonical Threadcrest repository and offers a fast-forward update and restart only when the checkout
has no tracked edits, all agents are idle, all integrated terminals are closed, and every split-pane draft is saved.
It fetches incremental Git objects, never resets or switches branches, and refuses divergent histories. If dependency
manifests changed, follow the manual update commands above instead; the app does not install new dependencies itself.
Packaged desktop apps retain their existing release-channel updater. Checking for updates never calls an AI model.

Split conversations can be resized by dragging their boundaries in either direction. Double-click a divider to
reset its ratio, or focus it and use arrow keys (Shift for larger steps), Home/End or Enter to reset. Resizing keeps
each session and composer mounted, with minimum sizes adjusted when the available window becomes too small.
