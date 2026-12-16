# Open-source landscape — 2026-12-16

Research question: is there already a small, cross-platform desktop application that records a
manifest of a folder of sequencing files and later verifies a copy, showing what is `OK`,
`NEW`, `MISSING`, or `MODIFIED`?

Method: targeted web search, GitHub API search, package registries (PyPI, crates.io), and primary
project documentation. "Not found" below means that these searches did not surface a relevant
lightweight tool; it is not a proof that none exists. The research was reading-only.

## What already exists

| Tool | What it does | Why it does not close the gap |
|---|---|---|
| [hashdeep / md5deep](https://github.com/jessek/hashdeep) | Recursively hashes files; its audit mode reports missing, new, and changed files. | CLI with plain-text output; a general-purpose hashing tool rather than a desktop workflow with an explicit folder/manifest screen and report. |
| [DataLad](https://www.datalad.org/) | Dataset versioning and transport built on Git-annex, with content identifiers and status. | Full dataset-management workflow and its dependencies; heavier than a quick local copy check. |
| [seqkit](https://github.com/shenwei356/seqkit) | `stats`, `sum`, `pair`, and sequence-aware checks. | CLI; sequence statistics do not replace a stored integrity manifest. |
| [PipeVal](https://github.com/uclahs-cds/package-PipeVal) | Validates pipeline inputs/outputs and checksums. | Pipeline-oriented command-line tool; not an interactive folder comparison. |
| [nanocheck](https://pypi.org/project/nanocheck/) | `manifest`, `verify`, and `check` commands. | Oxford Nanopore-specific, CLI only. |
| [czkawka](https://github.com/qarmin/czkawka) | Finds duplicate and broken files in a GUI. | Generic duplicate cleaning; has no manifest/verify history for a data handoff. |
| [KetraCopy](https://github.com/maniesh-NR/KetraCopy) | Copy/move with SHA-256 manifests and a GUI. | A transfer tool; the user has to copy through it. Its adoption is very small, so its longevity is unproven. |

No lightweight native desktop application focused on **manifest then verify** was found in the
targeted search. Fast cross-platform console tools are well covered and should remain the
reference for correctness (for example, `sha256sum -c`).

## The gap this project addresses

- **One small native window** for the manifest/verify workflow, available on macOS, Windows, and
  Linux without a browser, server, daemon, or language runtime.
- **Read-only verification** of data received from any source — no requirement to copy through
  a special tool.
- **Two clearly labelled confidence levels:** fast metadata check and full SHA-256.
- **An explicit status** per file and a report that can be shared with a collaborator.

The project does not try to replace genome/bioinformatics data managers, pipeline runners, or
checksum CLIs. The implementation should agree with those tools; for example, the hash of a
file must equal the value printed by `sha256sum`.

## Implementation notes that informed the brief

- The full hash must be streamed and run off the UI thread; hashing many terabytes can take
  hours. Fast mode must never be presented as proof of content identity.
- A partial or interrupted manifest needs a clearly marked state rather than being accepted as
  complete.
- Tests can use temporary directories and synthetic files; no real research data belongs in
  this repository.
