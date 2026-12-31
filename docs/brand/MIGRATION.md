# Threadcrest branding and compatibility

Threadcrest is an independent identity for the fork of Microsoft FreeHand. The mark depicts two interwoven threads forming a crest; the palette is deep navy, teal and violet. The welcome and startup animations use the same timings and choreography as the former app: trace the mark, move it left, wipe in the wordmark, then fly into the sidebar. Click and keyboard skipping and reduced-motion behavior remain.

## Public names

- Product and window title: Threadcrest.
- Distribution: `threadcrest-ai` (from the fork's Git repository; no PyPI publication is claimed).
- Command: `threadcrest`; compatibility alias: `freehand`.
- Electron app ID: `io.github.riverflow96.threadcrest`; native preview ID: `io.github.riverflow96.threadcrest.preview`.
- Desktop package name: `threadcrest-desktop`.

The GitHub repository remains RiverFlow96/FreeHand for link compatibility; this branch does not rename the repository or change its default branch. Electron and CLI update URLs point at the fork. CLI source installation pins the current fork branch. PyPI publishing is disabled until the owner has an independently verified publishing arrangement.

## Intentionally retained internal identifiers

Python imports, Rust crate and development fixture binary names, WebSocket/API contracts, JS compatibility globals, `FREEHAND_*` environment variables, and the `~/.freehand` state directory are retained. The desktop checks for an existing legacy Electron profile; it does not copy files. Do not run upstream and fork simultaneously against the same active profile. Finish tasks first and retain backups before upgrading.

Provider account credentials, OAuth identifiers, session IDs and data formats are unchanged. Nothing in the brand migration copies, reveals or exports credentials.

## Attribution

The original MIT license and third-party notices are retained unmodified. The custom logo geometry is original to this fork. The wordmark and tagline use outlined DejaVu Sans lettering; its font notices are in [wordmark-font-license.txt](wordmark-font-license.txt). No additional runtime font dependency is introduced.
