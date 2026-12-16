# SeqFolder Diff

[![CI](https://github.com/wevelostdancin/seqfolder-diff/actions/workflows/ci.yml/badge.svg)](https://github.com/wevelostdancin/seqfolder-diff/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

**`git status` for sequencing-data folders.** A small native desktop app that records a checksum
manifest of a folder and later tells you what arrived, changed, or went missing.

> **Status: bootstrap skeleton.** The repository contains project scaffolding, a product brief,
> and a minimal [CPUI](https://github.com/DEEIX-AI/cpui) window. Manifest creation and verification
> are not implemented yet. See the [product brief](docs/product-brief.md) for the planned MVP.

## What it will do

- Drop in a data folder and save a manifest: paths, sizes, mtimes, and SHA-256 hashes.
- Verify the folder against a saved manifest: `OK`, `NEW`, `MISSING`, `MODIFIED`.
- Fast mode compares size and mtime. Full mode streams SHA-256 in the background, with progress
  and cancel.
- Read-only: it never copies, moves, renames, or deletes data.
- Local-only: no network, database, or telemetry.
- One native binary for macOS, Windows, and Linux, built with
  [Rust](https://www.rust-lang.org/) and CPUI 0.3.

The first usable release is planned for v0.1; see the [roadmap](ROADMAP.md).

## Not in scope for v0.1

Copying or syncing data, deleting or renaming files, reading FASTQ/BAM contents, QC,
sample-sheet validation, cloud storage, and servers.

## Development

Prerequisites: Rust 1.89+ (the toolchain is pinned in `rust-toolchain.toml`).

```sh
git clone https://github.com/wevelostdancin/seqfolder-diff.git
cd seqfolder-diff
make hooks   # install the repository hooks (optional)
make check   # formatting, clippy, tests, build
cargo run --release
```

`make fast` is the pre-commit loop and `make fix` formats the code. See
[CONTRIBUTING.md](CONTRIBUTING.md) for the development workflow and review rules.

## Documentation

- [Product brief](docs/product-brief.md) — problem, users, MVP, acceptance criteria.
- [Open-source landscape](docs/research/2026-12-16-oss-landscape.md) — what already exists and
  why this tool is different.
- [ADR 0001: Rust and CPUI](docs/adr/0001-rust-and-cpui.md) — why these tools.
- [CHANGELOG](CHANGELOG.md) · [Roadmap](ROADMAP.md) · [Security](SECURITY.md) ·
  [Support](SUPPORT.md)

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md) first. Commits follow
[Conventional Commits](https://www.conventionalcommits.org/).

## License

Licensed under the [Apache License, Version 2.0](LICENSE). © 2026 Vitaly Pesnev.
