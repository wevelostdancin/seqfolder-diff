# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-16

### Added

- **Record a manifest.** Scan a folder recursively and save a versioned JSON manifest with
  relative paths, sizes, and nanosecond modification times. Fast mode records metadata; full
  mode also streams SHA-256 for every file. The manifest file is excluded from its own scan.
- **Verify a folder.** Compare a folder with a manifest and report `OK`, `MODIFIED`, `NEW`,
  `MISSING` and `UNREADABLE` (exists but could not be read). Full verification compares size and
  SHA-256 and ignores modification time; fast verification compares size and modification time
  and is labelled as a heuristic.
- **Streaming, parallel hashing.** SHA-256 is computed in a bounded worker pool across
  independent files (dynamic queue, `min(available_parallelism, 8, files)` workers), with a
  fixed 1 MiB buffer per worker, cooperative cancel and a metadata re-check after each file.
  Uses `sha2` 0.11 with its hardware-accelerated backends.
- **Progress, speed and ETA** from the real byte counter; cancel works during scanning and
  hashing and writes nothing. A manifest is saved only after the whole run succeeds.
- **Atomic saves and overwrite confirmation.** Manifests and reports are written to a temp file
  in the destination directory, fsynced and renamed. An existing destination is never replaced
  without an in-app confirmation naming the file.
- **Reports.** Copy a short text summary to the clipboard, or save a full report with recorded
  and current values for every problem. Both state the mode and whether hashes were checked.
- **Desktop UI (CPUI 0.3.0).** One window with a dark rail, light/dark themes, a virtualized
  sortable table, status filters, path search, a details inspector, drag-and-drop, native file
  dialogs and toast confirmations.
- **Tests and tooling.** 117 unit and acceptance tests (core hashing, scanning, manifest schema
  and atomic save, verification, reports, and a headless UI flow test), a benchmark harness
  (`examples/bench.rs`), and measured hashing notes.
- Bootstrap skeleton from `newproj agent`: project rules, product brief, open-source landscape
  notes, ADR for Rust + CPUI, community documents, issue templates, CI.

### Changed

- Replaced the Python scaffold from `newproj` with the Rust/CPUI stack.
- Switched from a software-only SHA-256 path to `sha2` 0.11 hardware backends after measuring
  ~0.30 GiB/s vs ~1.4–1.7 GiB/s per stream and ~5–8 GiB/s for the eight-file pool on this Mac.

### Fixed

- An overwrite guard now treats a dangling symlink as an existing destination, so `write_atomic`
  cannot replace it without explicit permission.

### Removed

- Python tooling and generated template files that do not apply to a Rust desktop application.

[Unreleased]: https://github.com/wevelostdancin/seqfolder-diff/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/wevelostdancin/seqfolder-diff/releases/tag/v0.1.0
