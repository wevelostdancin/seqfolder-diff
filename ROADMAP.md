# Roadmap

Current stage: **v0.1.0 implemented** — record, verify, report, progress and cancel work; the
desktop application is usable. See the [release notes](docs/release-notes/v0.1.0.md) for what
was verified and on which systems.

## v0.1 — first usable release (done)

- create a manifest for a dropped folder and save it;
- verify a folder against a saved manifest with `OK`, `NEW`, `MISSING`, `MODIFIED` (plus
  `UNREADABLE` when a file cannot be read);
- fast comparison (size + mtime) and full comparison (streamed SHA-256 with progress and cancel);
- copy or export the report; never modify the source data;
- builds and runs on macOS, Windows, and Linux.

## After v0.1 — not committed yet

These are ideas, not commitments. Each would need a new design and a new manifest schema version
where it changes the format.

- packaged installers with signing/notarization notes;
- a clearer post-verification report and machine-readable output;
- optional warnings for likely paired-end orphans and duplicates;
- an optional BLAKE3 mode, or a block (Merkle) manifest for one huge file — see the
  [hashing notes](docs/research/2026-12-16-hashing-strategy.md) and
  [ADR 0002](docs/adr/0002-hashing-strategy.md); measure on real hardware first;
- an explicit, clearly labelled sampling (“express”) mode that is never presented as proof;
- consuming an existing `SHA256SUMS` to avoid a second pass;
- performance work guided by measurements on real folders;
- a user-facing CLI on top of the same core.

Scope changes need a maintainer's approval and an update to the product brief.
