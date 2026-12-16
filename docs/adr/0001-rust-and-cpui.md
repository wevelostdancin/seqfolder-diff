# ADR 0001: Rust and CPUI for the desktop UI

- Status: accepted
- Date: 2026-12-16

## Context

SeqFolder Diff needs a small, local, cross-platform desktop interface for macOS, Windows, and
Linux. The interface is mostly a file list, a couple of dialogs, progress, and a status summary.
The work of hashing and comparing files belongs in a testable core; the UI should not own it.
The application should start quickly, be easy to distribute as a native binary, and avoid a
browser engine, a server, or a language runtime.

## Decision

- **Language:** Rust 1.89, edition 2024.
- **UI:** [CPUI](https://github.com/DEEIX-AI/cpui) 0.3.0, pinned exactly (`=0.3.0`). Optional
  CPUI companion crates are added only when the feature needs them.
- **UI model:** immediate mode: the application owns its state and describes the interface each
  frame; there are no retained widget objects.
- **Architecture:** manifest, hashing, and comparison logic are plain Rust and have no UI
  dependency. The CPUI window calls that core.
- **Runtime constraints:** local files only; no network, database, telemetry, or background
  service for v0.1.
- **Platform target:** macOS 13+, Windows 10+, Linux with glibc 2.28+.

## Alternatives considered

- **Tauri or Electron:** a web UI would make it easy to reuse HTML components, but it adds a
  webview/browser runtime and a heavier deployment. The brief calls for a small native utility,
  so a webview is not justified.
- **egui:** a mature Rust immediate-mode option. CPUI was chosen for this project for its CPU
  rendering and its widget set (virtualized tables and lists, file dialogs, drag-and-drop,
  clipboard). Revisit only if CPUI blocks a v0.1 requirement.
- **Python with Qt/Tk:** quick to prototype, but it adds a Python runtime and packaging work
  to a three-platform desktop release, and the rest of the core is naturally Rust.
- **CLI only:** simplest, and a CLI may be added later on top of the same core. The chosen
  product is a desktop tool for people who do not want to assemble a command or read raw
  output.

## Consequences

- CPUI is young (0.3, 0.x): releases may break the API. The version is pinned; an upgrade needs
  an ADR or an issue that records the migration and the test evidence.
- CPUI 0.3 was checked on 2026-12-16. It provides virtualized list/table support, file dialogs,
  OS drag-and-drop, clipboard access, multiple windows, a Canvas, and background threads with
  `Waker`. Optional crates provide desktop integration and notifications. It has no built-in
  network, database, async runtime, chart library, or Markdown renderer.
- Points to watch when implementing: Linux Wayland restricts window placement and global
  shortcuts; tray icons may be unavailable on GNOME without an extension; macOS notifications
  require an application bundle; `cpui` 0.3 API differs from unreleased documentation on the
  `dev` branch. Pin the release, read its own docs, and test each platform.
- The core can be tested without a display. UI smoke tests can be added with `cpui-test`.

## Sources checked

- CPUI repository and documentation: <https://github.com/DEEIX-AI/cpui>
- CPUI 0.3.0 on crates.io: <https://crates.io/crates/cpui/0.3.0>
- CPUI guide (background threads, windows, testing): <https://github.com/DEEIX-AI/cpui/blob/dev/docs/guide.md>
- CPUI open issues about widget limitations: <https://github.com/DEEIX-AI/cpui/issues/340>
