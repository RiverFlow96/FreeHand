# Threadcrest upstream integration, January 1 2027

Upstream baseline: Microsoft FreeHand 0.2.2 Preview and subsequent main
through a29b775308e4ec0345ef778d2d82e7e6f4bde676.
Fork baseline: 2e2fa5f1d1ac2ec4e6462dfe973cce326ba099c4 (priority backports).
The merge imports the upstream history; the conflict resolutions retain the fork's own architecture.

## Integration decisions

- Retain exact account selection, the native update_plan tool, partner/worker state, TODO draft
  workflows, split views, account-quota validation, Git graph and native read-only transport.
- Port the upstream retry/recovery, question and task timeline, queued-message model selection,
  session navigation, retained attachments, Git staging/review, safe snapshot and UI improvements.
- Import the 16 upstream UI locales, with Spanish and Simplified Chinese translations for the added
  fork-specific catalog keys; other locales use the English fallback for these fork-only labels.
  The upstream catalogs continue to validate and load locally. No conversation content is translated.
- Keep Threadcrest's scoped path policy: a session-relative fallback may read only authorized roots,
  never disclose metadata or reveal an out-of-scope file merely because a reply named it.
- Preserve the fork's release identity, update origin, explicit approval flow, idle checks, split draft
  preservation and source updater. Upstream automatic package installation, managed install/rollback
  and PyPI installation are deliberately excluded, as are the Microsoft-branded disk image and the
  Windows tray/full-quit protocol that is coupled to that updater. The new Windows title bar, taskbar
  count, shortcut fixes, context menu and document-thumbnail improvements are ported independently.
- The upstream release notes are historical upstream documentation, not a Threadcrest release claim.
  The Rust native production cutover is a separate effort and is not made by this merge.

## Validation

Run the existing mock provider and real-browser suites. No live provider API or user's model account
is needed. Treat native physical Windows/Wayland testing and any CI still in progress as unverified.

The recovery dialog now identifies the fork's installation guide rather than recommending a remote shell pipeline.
The fork's ChatGPT account selector is represented in the new user and connection JSON schema.
The local core run found 3382 passing tests before follow-up fixes; the Linux sandbox denies AF_UNIX socket creation,
so ACP and persistent MCP integration tests require an unrestricted CI runner. Follow-up checks cover the changed
scoped-file behavior, fork-specific schema, Git graph races, all 16 language packs and desktop mocks.
