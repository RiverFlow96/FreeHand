<p align="center">
  <img src="docs/brand/threadcrest-overview-crest.png" alt="Threadcrest — an AI development workbench" width="100%">
</p>

# Threadcrest

**One workspace. Many threads.**
An independent, local-first AI development workbench for organizing coding conversations, inspecting changes and keeping your development tools close.

[Website](https://riverflow96.github.io/Threadcrest/) · [Features](#features) · [Install from source](#install-from-source) · [Rust preview](#rust--tauri-preview) · [Compatibility](#compatibility) · [License](#license-and-attribution)

> **Version 0.3.0 (source).** Threadcrest is an independent fork of [Microsoft FreeHand](https://github.com/microsoft/FreeHand). The repository includes the experimental Rust/Tauri migration. The original Python/Electron architecture remains available. See the migration handoff before adopting the native preview for real work.

## Features

<p align="center">
  <img src="docs/brand/threadcrest-features-crest.png" alt="Threadcrest: multi-session workspace, Git graph, plan usage, accounts and previews" width="100%">
</p>

| Capability | What it does |
| --- | --- |
| **Split sessions** | Arrange and resize up to four coding conversations, each with its own composer and scrolling. |
| **Git commit graph** | Inspect branches, merges, references and commit history without invoking a model. |
| **Plan usage** | View five-hour and weekly limits when an authorized provider connection supplies them; unavailable data stays unknown. |
| **Account connections** | Manage separate provider connections explicitly. It does not switch accounts automatically. |
| **Live image previews** | Inspect supported generated images as a coding session works. |
| **Desktop notices** | Get attention when a reply completes or a session requires an input. |
| **Local-first workspace** | Work with projects, terminals and conversation records using the established local storage and provider settings. |

Provider operations require your own authorized connection. The application itself does not include a free model subscription.

### Session work tracking (preview)

Threadcrest's right session drawer shows the actual agent's plan, with pending, in-progress, completed and blocked
states. The native `update_plan` tool publishes a short checklist for substantial work and updates it at meaningful
milestones. The Agents panel links actual delegated sessions, their models and live status. No model is launched by
the panel itself.
See [the work-tracking contract and examples](docs/session-work-tracking.md).
Project TODO reads the root `TODO.md` checklist and prepares an editable, unsent conversation from selected tasks.
Completed or idle delegated agents move into a collapsible history rather than accumulating in the active list.
See [Project TODO](docs/project-todo.md).

## Install from source

The stable desktop entry point remains Python/Electron on `main`. The optional Rust/Tauri preview coexists with it and is not enabled by default. Release binaries for Threadcrest should only be trusted when published by the fork's maintainer.

```bash
git clone --branch main https://github.com/RiverFlow96/Threadcrest.git Threadcrest
cd Threadcrest
uv sync --locked --extra dev
uv run threadcrest --version
uv run threadcrest doctor
```

Start the desktop **Python/Electron** development shell (Node 22.12+; Linux x64, macOS and Windows preview):

```bash
cd desktop
npm ci
npm start
```

On a Wayland desktop such as Hyprland, use `npm start -- --ozone-platform=wayland` when needed. See [desktop setup](desktop/README.md) for packaging. For Windows (preview inherited from upstream 0.2.0), install [Git for Windows](https://git-scm.com/download/win) and use [install.ps1](install.ps1) as documented in the [Windows setup guide](docs/windows.md). You can also start the local web interface with `uv run threadcrest web`.

No model call is made by the version or doctor commands.

## Rust + Tauri preview

The native preview runs offline by default; connected modes require explicit configuration. See [the preview README](desktop-tauri/README.md), [migration map](rust/MAP.md), and [handoff](rust/HANDOFF.md) for supported modes and known gaps.

```bash
cargo build --locked --manifest-path desktop-tauri/Cargo.toml
desktop-tauri/target/debug/freehand-tauri-fixture
```

This is not a declaration of complete production parity with the Python/Electron app. No production-ready native package or new signed release is implied by this source version. The native binary intentionally retains its fixture name in this development branch.

## Compatibility

Existing `~/.freehand` local state, session formats, environment variable names, internal API namespaces and Python import paths are preserved. The CLI's new public entry point is `threadcrest`; `freehand` is retained as a compatibility alias. No credentials are copied or migrated by the rebrand. For more detail see [brand migration](docs/brand/MIGRATION.md).

To update a development checkout, finish active tasks, use `git pull --ff-only`, and repeat the same setup commands. The fork's Electron update feed targets **RiverFlow96/Threadcrest**, not Microsoft releases. No upstream binary is installed automatically.

## Documentation

- [Usage](docs/usage.md) and [configuration](docs/config.md)
- [Workbench](docs/workbench.md) and [web interface](docs/web-ui.md)
- [Security model](docs/security.md) and [container isolation](docs/container.md)
- [Desktop](desktop/README.md) and [Rust preview](desktop-tauri/README.md)

**Security:** Python/Electron model commands run with the user's permissions. Use a container or VM when running untrusted code. Native connected modes have separately documented limits; refer to their preview instructions rather than assuming a production sandbox.

## License and attribution

Threadcrest is distributed under the MIT license. Its upstream foundation is Microsoft FreeHand, copyright Microsoft Corporation. The original [MIT license](LICENSE) and [third-party notices](THIRD_PARTY_NOTICES.md) are preserved. Threadcrest has its own name and visual identity; the project is not affiliated with, endorsed by, or sponsored by Microsoft.

Historical upstream research, benchmarks and announcement history are available in the [original FreeHand repository](https://github.com/microsoft/FreeHand). Those upstream results are not new Threadcrest benchmark claims.
