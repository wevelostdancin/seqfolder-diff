# SeqFolder Diff v0.1 — design

Status: accepted for implementation · 2026-12-16

This document settles the open questions in the [product brief](../../product-brief.md) and records
the choices that the implementation plan relies on. The maintainer's directive for this round is
full v0.1 delivery in one pass: implementation, tests, documentation, acceptance evidence, and a
working native application. No decisions are deferred to a later design round; items that are
genuinely outside v0.1 are named as such with the reason.

## Intent

SeqFolder Diff is a small local desktop utility for a folder of sequencing data. It records a
manifest of the folder's files and later compares a copy with that manifest, showing `OK`,
`MODIFIED`, `NEW`, `MISSING` (and `UNREADABLE` for a file that exists but cannot be read). It is
read-only with respect to the data and needs no network, database, server, or telemetry.

A manifest is useful only if a person can trust what it proves. The interface therefore keeps
two confidence levels visibly apart:

- **Full check** reads every byte and records or compares a SHA-256 hash. It is the only mode
  that can prove content identity.
- **Fast check** compares path, size, and modification time. It is a heuristic and is labelled as
  one everywhere, including in copied and saved reports.

## Goals and non-goals

Goals (from the product brief's acceptance criteria):

- record a manifest for a folder, in fast or full mode, and save it safely;
- verify a folder against a saved manifest with the four content statuses plus an honest error
  state;
- keep the window responsive; show honest progress, speed, and ETA; allow cancellation;
- copy a short summary and save a full human-readable report that state the mode and whether
  hashes were checked;
- never modify, move, or delete source data; never overwrite an existing manifest without a
  clear confirmation;
- keep manifest/comparison logic independent of the UI and testable without a display;
- build and run on macOS 13+, Windows 10+, and Linux glibc 2.28+.

Non-goals for v0.1: copying, moving, renaming or deleting data; reading FASTQ/BAM content; QC;
sample-sheet validation; paired-end/duplicate heuristics; cloud storage; a user-facing CLI;
installers and signing; BLAKE3, block manifests, sampling, and multi-algorithm manifests (see
[ADR 0002](../../adr/0002-hashing-strategy.md)); localization; persisted settings; a manifest
editor.

## Approaches considered

**UI stack — CPUI 0.3.0 (chosen).** ADR 0001 already fixed Rust + CPUI and the pin `=0.3.0`.
The app is a single window with a table, dialogs, file dialogs, drag-and-drop and clipboard; all
are CPUI widgets. A webview (Tauri/Electron) would add a browser runtime for a utility that the
brief explicitly wants small and native; a CLI-first design would drop the main user group.

**Hashing — SHA-256 only, parallel across files (chosen).** SHA-256 is the only hash in v0.1 and
its hex value is exactly what `sha256sum` prints. Parallelism is at the file level: a pool of
worker threads hashes different files at once, which the notes and a local benchmark show is the
large win. Per-file SHA-256 stays a standard digest. BLAKE3, block (Merkle) manifests, and
sampling are analysed in [the hashing notes](../../research/2026-12-16-hashing-strategy.md) and
left out of v0.1 because they change the proof story or the manifest format; the manifest
carries an `algorithm` field so a future mode can be added without pretending the old format
changed meaning. A benchmark harness is included so the decision can be re-taken on real
hardware on all three operating systems.

**Concurrency — one background thread per job, a scoped worker pool inside it.** The UI thread
never scans or hashes. A job thread owns the operation and reports through a channel plus CPUI's
`Waker`; `App::update` drains the channel. The hashing worker pool is `std::thread::scope` with
a shared work queue, atomic byte/file counters, and an `AtomicBool` cancellation flag. No async
runtime is needed. A single worker thread would leave most cores idle while hashing many files.

**Persistence — one JSON document, atomic replace, never partial.** Manifests are small,
human-readable JSON with a schema version. A manifest is written only after the whole operation
succeeds, to a temporary file in the destination directory, fsynced and renamed into place.
There is no partial or resumable manifest in v0.1; a cancelled job writes nothing and leaves an
existing file untouched.

**Manifest location — anywhere the user chooses, default outside the folder.** The save dialog
opens in the folder's parent and suggests `<folder-name>.seqfolder.json`. The manifest file is
excluded from scans when it lies inside the chosen folder. A report is an ordinary file: if the
user saves it inside the verified folder, the next verification will list it as `NEW`; the save
dialog warns about that. This keeps the rule simple and never hides a real change to the folder.

## Decisions

### Modes and status semantics

| Recorded → current | Fast check | Full check |
|---|---|---|
| path in manifest, no current file | `MISSING` | `MISSING` |
| path only in the current scan | `NEW` | `NEW` |
| size differs | `MODIFIED` | `MODIFIED` (hash not computed) |
| size equal, mtime differs | `MODIFIED` | hash compared: `OK` if equal, else `MODIFIED` |
| size and mtime equal | `OK` | hash compared: `OK` if equal, else `MODIFIED` |
| file exists, cannot be read | metadata comparison only | `UNREADABLE` |
| file changes while being hashed | not applicable | `MODIFIED`, with a note |

- **Fast** compares the recorded and current `size` and `mtime_ns` exactly. It never opens the
  file. It is labelled “Fast check — metadata only · heuristic, not proof”.
- **Full** compares `size`, then the SHA-256 of the content. Modification time is ignored in full
  mode: a copied file with a fresh mtime is still `OK` when the bytes are identical. The report
  states `Hashes checked: yes — SHA-256 (full check).` A fast report instead says
  `Hashes were NOT checked — fast check compares size and modification time only (heuristic,
  not proof).`
- A manifest recorded in **fast** mode has no hashes. Full verification of it is refused with a
  clear message (“This manifest was recorded in fast mode and has no SHA-256 hashes. Verify in
  fast mode or record a new full manifest.”); the UI disables the full option and says why.
  A **full** manifest may be verified in fast mode; that is a heuristic run and the report says
  hashes were not checked.
- `UNREADABLE` is an error state, not one of the four content states: the file exists in the
  current scan but reading it failed during full verification. It is never counted as `OK`.
- A file whose metadata changes between the scan snapshot and the end of its hash is reported
  `MODIFIED` with the note “File changed while it was being hashed.” Creating a manifest aborts
  on the same condition and writes nothing: a manifest must not record a hash of a moving file.
- A path that was a file in the manifest and is now a directory (or a skipped symlink) is
  `MISSING`: it is not a regular file in the current scan. Directories themselves are not
  entries and empty directories are not recorded.
- Statuses are always shown with a word and an icon as well as colour.

### Manifest schema (version 1)

```json
{
  "format": "seqfolder-diff-manifest",
  "schema_version": 1,
  "created_at": "2026-12-16T11:14:05Z",
  "mode": "full",
  "algorithm": "sha256",
  "entries": [
    {
      "path": "reads/sample_R1.fastq.gz",
      "size": 123456789,
      "mtime_ns": 1797419645000000000,
      "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    }
  ]
}
```

- `format` is the constant `seqfolder-diff-manifest`; `schema_version` is `1`.
- `created_at` is RFC 3339 UTC with a `Z` suffix (`YYYY-MM-DDTHH:MM:SSZ`), generated when the
  manifest object is created after a successful scan/hash.
- `mode` is `"fast"` or `"full"`. `algorithm` is present only for full manifests and must be
  `"sha256"`. Fast manifests have no `algorithm` and no `sha256` values.
- `entries` is sorted by `path` (Unicode code point order). `path` is relative to the chosen
  root, UTF-8, with `/` separators; it must not be empty, absolute, contain a backslash, control
  character, empty component, `.` or `..`. Paths are compared exactly (case-sensitively) across
  platforms. Duplicate paths are invalid.
- `size` is bytes; `mtime_ns` is a signed count of nanoseconds since the Unix epoch (UTC); it is
  read from `SystemTime` and may be negative for pre-1970 timestamps. The UI displays UTC.
- `sha256` is 64 hexadecimal characters; output is lowercase. Validation accepts either case and
  comparison is case-insensitive.
- Validation is strict about the shape and mode consistency, and rejects unknown
  `schema_version` with a message naming the version. Unknown extra fields are ignored so a
  newer writer can add metadata without breaking an old reader; the schema version is bumped for
  any change in meaning.
- An empty folder is a valid manifest with `entries: []`.
- **Partial manifests do not exist in v0.1.** A manifest is only written after scanning (and
  hashing, in full mode) completed; cancellation and errors write nothing. There is no
  `partial`/`interrupted` state to accept or reject later.

### Scanning

- Recursion follows real directories only. Symbolic links are never followed; symlinked files
  and directories are skipped and counted (`skipped_symlinks`), shown in the UI and report when
  nonzero. Special files (sockets, FIFOs, devices) are skipped and counted separately.
- Hidden files and directories are included. Names are not filtered by extension or by name.
- Unreadable directories abort manifest creation with the path in the message. In full mode a
  file that cannot be read also aborts manifest creation; in fast mode files are never opened,
  so an unreadable file is recorded by metadata and can only surface as `UNREADABLE` in full
  verification. During full verification a file that cannot be read becomes `UNREADABLE`; an
  unreadable directory is a fatal error because the scan cannot be trusted to be complete.
- A path whose name is not valid UTF-8, or contains a backslash or control character, is an
  error naming the path; silently lossy names would make the manifest unsafe.
- Scanning is deterministic: entries are sorted by relative path. Scanning checks the cancel
  flag and reports the number of files found while it runs.
- The manifest file itself is excluded when it lies inside the root (its relative path is
  passed to the scan). Report files are not excluded.
- Roots are used as the user gave them for display and scanning; comparison is by relative path.
  The manifest self-exclusion check canonicalises the root and the destination's parent (so a
  symlinked root resolves to its target) before comparing; displayed paths stay the user's paths.

### Hashing

- SHA-256 from the `sha2` crate (RustCrypto), streamed with a 1 MiB buffer per worker. No data
  file is ever read wholly into memory. The `sha256` output is lowercase hex.
- `sha256_files(targets, threads, cancel, on_progress)` hashes a set of files in parallel:
  dynamic work queue, one `std::thread::scope` worker per thread (at most the target count),
  atomic byte and file counters, a callback every ~50 ms, and an `AtomicBool` checked after each
  buffer read and before opening a file.
- Default thread count: `min(available_parallelism, 8, number of files)`, at least 1. The
  benchmark example can override it to measure other values.
- After a file is hashed, its metadata is read again and compared with the scan snapshot (size,
  mtime_ns). A mismatch yields `Changed`; I/O failures yield `Failed(message)` for that file;
  cancellation yields `Err(Cancelled)` for the whole operation.
- Progress for the UI: scanning (`files_found`), then hashing (`bytes_done`, `total_bytes`,
  `files_done`, `total_files`). The UI derives speed and ETA from the byte counter and elapsed
  time, labels ETA as an estimate, and never shows a percentage without bytes.
- Cancellation is cooperative; the job thread returns `Cancelled`, the UI returns to the form,
  and no manifest/report is written. An existing manifest is untouched.

### Verification and reports

- `verify_folder(root, manifest, manifest_path, mode, exclude, cancel, on_progress)` returns a
  `Report` containing: root, manifest path, manifest `created_at`/mode, verify mode, generated
  timestamp, rows (path, status, recorded `Option<FileEntry>`, current `Option<FileEntry>`,
  note), summary counts, skipped symlink/special counts, and `hashes_checked`.
- Rows are produced for every manifest path and every current regular file; sorted by path in
  the core report. The UI applies its own sort and filters without changing the report.
- In full mode only files whose size equals the recorded size are hashed; a size difference is
  already `MODIFIED`. Current SHA-256 values are recorded for hashed files, so the inspector can
  show recorded and current digests. `NEW` files are not hashed.
- `summary_text(report)` is the short clipboard report: header (folder, manifest, time, mode,
  hashes checked yes/no), counts, every non-`OK` row, and the plain-language meaning of the mode.
  If everything matches it says so and lists no files. It never truncates the problem list.
- `full_report(report)` is the saved report: the same header and summary, then every row with
  details for non-`OK` rows (size / mtime / SHA-256 recorded → current and the note), then the
  `OK` list and the notes (symlinks skipped, meaning of the mode, manifest was not modified).
  Sizes are shown with exact bytes and IEC units (B, KiB, MiB, GiB).
- `save_report(path, text, overwrite)` and `save_manifest(path, manifest, overwrite)` share an
  atomic write: temp file in the same directory (create-new), write, `sync_all`, rename, clean
  up the temp file on any error. With `overwrite == false`, an existing destination is an
  `AlreadyExists` error and the existing file is not touched. The UI asks the user to confirm
  before calling with `overwrite == true`.
- Default file names: `<root-name>.seqfolder.json` and `<root-name>.seqfolder-report.txt`,
  suggested in the root's parent directory.

### Application and interaction

- One window, 1180×780 (minimum 1000×680), resizable. CPUI 0.3.0 immediate-mode state machine.
  A dark “ink” left rail carries the brand, two accessible `sidebar_item` destinations
  (`Record manifest`, `Verify folder`), and a read-only/local-only note. The main surface
  follows the system light/dark appearance with a custom teal/ink theme.
- **Record**: folder path field + Choose folder… button (drop anywhere also works); two mode
  cards (Full — SHA-256, recommended; Fast — metadata only, heuristic); primary `Create
  manifest…`. It opens the save dialog, suggests the default path, then (if the target exists)
  shows an in-app confirmation dialog naming the file before replacing it. After confirmation
  the job starts. Progress shows stage, files, bytes, speed, ETA, and a Cancel button. On
  success the manifest is saved and a summary is shown with `Verify this folder →` and `Record
  another`. On cancel or error nothing is written and the message is shown inline.
- **Verify**: folder field + manifest field, each with a Choose… button; dropping a folder or a
  manifest file onto the window fills the matching field. A manifest is loaded and validated as
  soon as it is chosen; a card summarises its date, file count, total size and mode. Mode
  choice defaults to the manifest's mode; full is disabled with an explanation for fast
  manifests. `Verify folder` starts the background job. Errors are inline and actionable.
- **Result**: a direct verdict heading (“Copy matches the manifest”, “Metadata matches the
  manifest”, or “Copy does not match the manifest”), a status badge, a summary sentence, a
  context line (folder, manifest, checked time), a proportional status strip, a colour legend,
  a status filter toggle group (All, Problems, OK, Modified, New, Missing, and Unreadable when
  nonzero), a path search field, a virtualized sortable table (Status, Path, Size; each path has
  a plain-language reason line under it), and a details inspector for the selected row (path,
  status and reason; recorded and current size, mtime, SHA-256; note). The table sorts by
  Status (problems first), Path, or Size; a header click cycles ascending/descending/none. The
  default order is problems first, then path. The first problem is selected after a run.
  Actions: `Copy summary`, `Save report…`, `Verify again`, `Edit inputs`. Saving a report uses
  the same overwrite confirmation; saving it inside the verified folder shows a warning that it
  will appear as `NEW` next time.
- **Drop and dialogs**: dropping files anywhere in the window routes them: a directory fills the
  folder, a JSON file is validated as a manifest. An invalid manifest shows an error and leaves
  the previous state usable. A hover hint appears while files are over the window. File dialogs
  use CPUI's native dialog API. Save-dialog cancellation changes nothing.
- **Threading**: `App::update` drains job events from an `mpsc` channel; the job thread calls
  `Waker::wake` after every event. Scanning, hashing, manifest loading and report
  formatting/saving run on worker threads; a manifest load is generation-stamped so a stale
  result is ignored, and Verify pressed during a load runs as soon as it arrives. `App::ui`
  never reads or writes a file itself: it only renders state, applies quick metadata checks
  (`is_dir`/`is_file`, destination existence, exclusion lookup) and quick state changes. The
  table is CPUI's virtualized table. While a job is active the navigation is locked and the
  relevant screen shows progress and Cancel; once the atomic manifest save begins, Cancel is
  disabled and the view says the manifest is being written safely.
- **Accessibility**: interactive controls are real CPUI widgets (buttons, inputs, sidebar items,
  table selection, dialogs); status is word + icon + colour; focus rings are CPUI defaults; text
  contrast targets 4.5:1; ETA and progress are textual as well as a bar.

### Error handling

`CoreError` is the single core error type: `Cancelled`, `Folder { path, message }`,
`File { path, message }`, `UnsupportedPath { path, reason }`, `Manifest(String)`,
`NoHashes`, `ChangedDuringHash { path }`, `AlreadyExists(PathBuf)`, `Io { path, message }`.
Messages are user-readable English sentences with the path. The UI shows the message in an
inline alert with a suggestion (retry, choose another folder, record a full manifest, etc.).
No `unwrap`/`expect` on user input or filesystem results in non-test code; poisoned locks are
handled without panicking.

### Module layout

```
src/lib.rs               pub mod core; (and app for tests? app stays binary-side)
src/main.rs              cpui::run(Options…, App::default())
src/app.rs               CPUI App: state, screens, job plumbing, widgets, theming
src/theme.rs             custom light/dark/rail themes
src/core/mod.rs          CoreError, Progress, re-exports
src/core/types.rs        Mode, FileEntry, Manifest? (Manifest in manifest.rs), helpers
src/core/time.rs         RFC 3339 UTC formatting, epoch-ns → UTC display
src/core/scan.rs         scan_folder, ScanEntry, ScanResult
src/core/hash.rs         sha256_reader, sha256_files, HashTarget, HashOutcome, HashProgress
src/core/manifest.rs     Manifest, create_manifest, load/save/validate, atomic write, exclusions
src/core/verify.rs       Status, Row, Summary, Report, verify_folder
src/core/report.rs       summary_text, full_report, format_bytes, default names
examples/bench.rs        benchmark harness (dev tool; no product CLI)
tests/acceptance.rs      black-box acceptance tests against the product brief
```

The core never depends on CPUI. UI code does not own manifest or comparison rules.

## Acceptance mapping

| Brief criterion | Evidence |
|---|---|
| manifest → change/add/remove → exactly `MODIFIED`/`NEW`/`MISSING`, rest `OK` | core verify tests and acceptance test |
| full SHA-256 equals `sha256sum` | NIST vectors + `shasum -a 256` cross-check in acceptance test (Unix) |
| unchanged folder verifies all `OK` in both modes | core + acceptance tests |
| source data never modified/moved/deleted | snapshot of path/size/mtime/hash before and after in tests; read-only code paths |
| hashing does not load file into memory; progress and cancel work on a large file | streaming reader tests, progress/cancel tests, large-file manual test |
| window stays responsive during scan and hashing | background job + `Waker`; manual UI run with a large folder; progress screenshots |
| manifest and report saved; existing manifest not silently overwritten | `save_manifest` overwrite tests + UI confirmation + manual check |
| unit tests without display; `make check` on Linux, macOS, Windows in CI | `cargo test` core tests; `make check` locally; existing CI matrix (Linux/macOS/Windows) |
| short manual test recorded in release notes | `docs/release-notes/v0.1.0.md`: macOS manual run; Linux automated check where available; Windows CI statement, honestly labelled |

## Known limits and honest wording

- A fast check can say `OK` for a file whose bytes changed while size and mtime stayed the same.
  The UI and every report call it a heuristic and never claim proof.
- SHA-256 of one huge file uses one core; v0.1 does not split a single file across threads
  (a block/Merkle manifest would be a different digest and format — see the hashing notes).
- Symlinks are not recorded; a replaced symlink or a file behind a symlink is outside the
  manifest's promise.
- Full verification reads every byte of every file whose size matches; it is bounded by disk
  speed, not by SHA-256.
- Manifests are loaded into memory; a manifest for millions of files is proportionally large.
- Windows/Linux runtime behaviour is covered by the CI matrix and shared code paths; manual UI
  verification in this round was done on macOS only where a desktop is available, and the
  release notes say exactly what was and was not run.
