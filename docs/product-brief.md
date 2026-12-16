# SeqFolder Diff — product brief

Status: draft for v0.1 · 2026-12-16

## Summary

SeqFolder Diff is a small local desktop utility for a folder of sequencing data. It answers two
questions:

1. **What was in this folder when it was sent?** — record a manifest.
2. **Is this copy still the same?** — verify the folder against that manifest.

Think of `git status` for a sequencing-data folder: after a transfer, show what is `OK`, what
is new, what is missing, and what changed. It is read-only with respect to the data.

## Problem

Data move between sequencing centres, collaborators, external disks, and compute clusters. A
copy can finish with a missing file, a truncated file, or a file that was changed later. The
usual checks are fragmented:

- `seqkit stats` answers biological questions but does not compare a folder with an earlier
  state;
- `sha256sum -c` and `hashdeep` can verify checksums, but leave you reading terminal output;
- DataLad and similar tools solve a larger reproducibility problem and need more setup than a
  quick local check;
- a custom script is easy to write but easy to get subtly wrong.

The details and links are in the
[open-source landscape](research/2026-12-16-oss-landscape.md).

## Intended users

- A research software engineer accepting or handing off sequence data.
- A bioinformatician checking data before starting a pipeline.
- A lab member who wants a quick, non-destructive second opinion after copying files.

## MVP (v0.1)

### Primary flow

1. **Create manifest.** Drop a folder (or choose it with a file dialog), choose fast or full,
   and save a manifest file.
2. **Verify.** Drop the folder and the saved manifest. See a summary and a sortable table of
   files with a status: `OK`, `NEW`, `MISSING`, or `MODIFIED`.
3. **Report.** Copy the summary or save a human-readable report. Inspect a row for its path,
   recorded and current values.

### Required behaviour

- Scan folders recursively and represent paths relative to the chosen root. The manifest holds
  only data; no source file is changed.
- **Fast mode** compares path, size, and modification time. Label it clearly as a heuristic.
- **Full mode** computes SHA-256 in a background thread, streams files instead of loading them
  into memory, shows progress, and can be cancelled. SHA-256 is the only hash in v0.1.
- `NEW` means a file exists now but not in the manifest; `MISSING` means the opposite;
  `MODIFIED` means the recording differs; `OK` means the checked properties match.
- Only one folder and one manifest are open at a time. Large folders must not freeze the window;
  the table is virtualized.
- Save manifests atomically (write a temporary file and rename it). Never overwrite a manifest
  without a clear confirmation chosen by the user.
- Copy a short text report and save a report file; state the mode used and whether hashes were
  checked. No network, database, telemetry, or server.

### Out of scope for v0.1

Copying, moving, renaming, or deleting data; syncing; reading FASTQ/BAM content; QC;
sample-sheet validation; paired-end or duplicate heuristics; multiple hashes; cloud storage;
a CLI; installation packages and signing.

### Constraints

- Rust 1.89, edition 2024, CPUI 0.3.0 pinned (`=0.3.0`); see [ADR 0001](adr/0001-rust-and-cpui.md).
- macOS 13+, Windows 10+, Linux glibc 2.28+.
- Local paths only. Data stays on the machine.
- Keep manifest and comparison logic free of UI dependencies, so that it can be unit tested.

### Acceptance criteria for v0.1

- [ ] Create a manifest for a test folder, change one file, add one, remove one, and verify:
      exactly those three files receive `MODIFIED`, `NEW`, and `MISSING`; other files are `OK`.
- [ ] A full-mode SHA-256 equals the value produced by `sha256sum` for the same file.
- [ ] An unchanged folder verifies as all `OK` in both modes.
- [ ] A file is never modified, moved, or deleted by creating a manifest or verifying.
- [ ] Hashing a file does not load it into memory; progress and cancel work on a large file.
- [ ] The window stays responsive during scan and hashing.
- [ ] A manifest and report can be saved; an existing manifest is not silently overwritten.
- [ ] Unit tests run without a display; `make check` passes on Linux, macOS, and Windows in CI.
- [ ] A short manual test on all three systems is recorded in the release notes.

### Open questions to settle in the design step

- Exact manifest JSON schema (paths, mtime units, optional hash, schema version), including how
  to represent an interrupted or partial manifest.
- How to treat symlinks, hidden files, unreadable files, and files that change while hashing.
- When the fast mode is trustworthy enough for `OK`, and how the UI communicates the difference
  from a full check.
- Whether a scan should exclude the manifest/report when those files are placed inside the
  chosen folder.
- Report format and the wording of the summary shown after verification.
