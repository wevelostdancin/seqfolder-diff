# Roadmap

Current stage: **bootstrap skeleton** (repository scaffolding only; no manifest features yet).

## v0.1 — first usable release

Scope is defined by the acceptance criteria in the [product brief](docs/product-brief.md):

- create a manifest for a dropped folder and save it;
- verify a folder against a saved manifest with `OK`, `NEW`, `MISSING`, `MODIFIED`;
- fast comparison (size + mtime) and full comparison (streamed SHA-256 with progress and cancel);
- copy or export the report; never modify the source data;
- builds and runs on macOS, Windows, and Linux.

## After v0.1 — not committed yet

- packaged installers with signing/notarization notes;
- a clearer post-verification report and machine-readable output;
- optional warnings for likely paired-end orphans and duplicates;
- performance work guided by measurements on real folders.

Items after v0.1 are ideas, not commitments. Scope changes need a maintainer's approval and an
update to the product brief.
