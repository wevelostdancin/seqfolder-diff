# SeqFolder Diff

[![CI](https://github.com/wevelostdancin/seqfolder-diff/actions/workflows/ci.yml/badge.svg)](https://github.com/wevelostdancin/seqfolder-diff/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

**`git status` for sequencing-data folders.** A small native desktop app that records a checksum
manifest of a folder and later tells you what arrived, changed, or went missing.

> **Status: v0.1.0.** Manifest creation, verification, reports, progress and cancel are
> implemented and covered by unit, acceptance and headless UI tests. macOS is verified by hand;
> Linux and Windows cross-compile and are covered by the CI matrix. See the
> [release notes](docs/release-notes/v0.1.0.md) for exactly what was run and what still needs
> a manual check on Linux and Windows.

## What it does

- **Record a manifest.** Drop in a folder, choose **Full check — SHA-256** or **Fast check —
  metadata only**, and save a JSON manifest.
- **Verify a copy.** Pick the folder and the manifest and get one status per file: `OK`,
  `MODIFIED`, `NEW`, `MISSING` (plus `UNREADABLE` when a file exists but cannot be read).
- **Inspect and report.** Sort and filter the virtualized table, open a file's recorded and
  current values, copy a short summary, or save a full text report.
- **Read-only and local.** Source files are only read. Nothing is moved, renamed, or deleted.
  There is no network, database, server, or telemetry.

![Verification result screen](docs/images/verify-result.png)

## The two checks

| | Fast check | Full check |
|---|---|---|
| Reads | metadata only | every byte |
| Compares | path, size, modification time | path, size, SHA-256 |
| Proves content is identical? | **no — a heuristic** | **yes** |
| Use it when | you want a quick first look | you need a trustworthy answer |

Full mode ignores modification time: a copied file with a fresh mtime is `OK` when its bytes are
identical. Fast mode can say `OK` for a file whose content changed while its size and mtime
stayed the same — it is labelled as a heuristic in the window and in every report.

A manifest recorded in fast mode has no hashes, so full verification of it is unavailable; record
a new full manifest. A full manifest can still be verified in fast mode, and the report then
states that hashes were not checked.

## Quick start

Requires Rust 1.89 or newer (`rust-toolchain.toml` pins the toolchain and components).

```sh
git clone https://github.com/wevelostdancin/seqfolder-diff.git
cd seqfolder-diff
cargo run --release
```

Or build the binary and run it directly:

```sh
cargo build --release
./target/release/seqfolder-diff
```

The window has two screens:

1. **Record a manifest** — type or drop a folder, choose the mode, press `Create manifest…`,
   and pick where to save it. The default name is `<folder-name>.seqfolder.json`, suggested in
   the folder's parent directory. If the destination exists, the app asks before replacing it.
   Progress shows the stage, files, bytes, speed, an estimated time left, and a Cancel button.
   Cancelling or an error writes nothing.
2. **Verify a folder** — type, drop, or choose the folder and the manifest. A card summarises
   what the manifest recorded. Choose the mode (full is the default for a full manifest), press
   `Verify folder`, and read the result. `Verify again` repeats the check; `Edit inputs` goes
   back to the fields; `Copy summary` puts the short report on the clipboard; `Save report…`
   saves the full report.

![Record a manifest screen](docs/images/record-manifest.png)

You can drag a folder or a manifest onto the window on any screen. The manifest is excluded from
its own scan if you save it inside the folder. A report saved inside the verified folder becomes
an ordinary file there, so the next verification lists it as `NEW`; the app warns about that.

## Manifest format

A manifest is one human-readable JSON document, schema version 1:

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

- Paths are relative to the chosen root, UTF-8, with `/` separators.
- `mtime_ns` is nanoseconds since the Unix epoch (UTC); `size` is bytes.
- Full manifests carry `"algorithm": "sha256"` and a `sha256` value per entry. Fast manifests
  have neither.
- `entries` is sorted by path. `schema_version` must be `1`; another version is rejected with a
  message rather than guessed at.
- The manifest is written only after a complete successful run, through a temporary file in the
  destination directory, `fsync`, and an atomic rename. A cancelled or failed run never leaves a
  partial manifest.

The SHA-256 of a file is exactly the value `sha256sum` prints, so an independent check is:

```sh
cd /path/to/folder
shasum -a 256 reads/sample_R1.fastq.gz     # macOS
sha256sum reads/sample_R1.fastq.gz         # Linux
```

## Limits and honest wording

- A full check reads every byte; it cannot be faster than the disk or network. Hashing runs in
  parallel across files, but one huge file uses one core in v0.1.
- Fast check is a metadata heuristic, not proof of content identity.
- Symbolic links are never followed and are not recorded; they are counted and shown as skipped.
  Special files are skipped the same way. Hidden files are included.
- A file name that is not valid UTF-8, or contains a backslash or a control character, is
  reported as an unsupported path rather than mangled into a manifest.
- A file whose size or modification time changes while it is being hashed is reported as
  `MODIFIED` (verification) or aborts the run (manifest creation).
- v0.1 records SHA-256 only. BLAKE3, block manifests and sampling are analysed in the
  [hashing notes](docs/research/2026-12-16-hashing-strategy.md) and left for a later version.

## Development

```sh
make fast    # cargo fmt --check + cargo clippy
make check   # fmt, clippy, tests, build — the gate before a commit
make fix     # cargo fmt
make hooks   # install the repository hooks (optional)
make bench   # release-mode SHA-256 benchmark (examples/bench.rs)
```

The layout is intentionally small:

- `src/core/` — manifest, scan, hashing, verification, reports. Plain Rust, no UI dependency,
  unit tested without a display.
- `src/app.rs` — the CPUI immediate-mode application: screens, background jobs, dialogs,
  table and details inspector.
- `src/theme.rs` — the light/dark themes and the dark rail.
- `tests/` — core unit tests, the black-box acceptance suite, and headless UI flow tests.
- `examples/bench.rs` — benchmark harness for the hashing engine (not a product CLI).
- `docs/` — product brief, design, ADRs, hashing notes, release notes.

Run the benchmark in release mode, on a real folder or on synthetic files:

```sh
cargo run --release --example bench -- --files 8 --size-mb 64
cargo run --release --example bench -- --dir /path/to/test/folder --threads 1,2,4,8
```

See [CONTRIBUTING.md](CONTRIBUTING.md) for the workflow and review rules.

## Documentation

- [Product brief](docs/product-brief.md) — problem, users, MVP, acceptance criteria.
- [v0.1 design](docs/superpowers/specs/2026-12-16-seqfolder-diff-v0.1-design.md) — manifest
  schema, status semantics, UI and acceptance mapping.
- [Hashing strategy notes](docs/research/2026-12-16-hashing-strategy.md) — what a full check
  costs, what BLAKE3/block hashes/sampling would and would not buy, benchmark results.
- [Open-source landscape](docs/research/2026-12-16-oss-landscape.md) — prior art and the gap.
- [ADR 0001: Rust and CPUI](docs/adr/0001-rust-and-cpui.md) ·
  [ADR 0002: Hashing strategy](docs/adr/0002-hashing-strategy.md)
- [Release notes v0.1.0](docs/release-notes/v0.1.0.md) ·
  [CHANGELOG](CHANGELOG.md) · [Roadmap](ROADMAP.md) · [Security](SECURITY.md) ·
  [Support](SUPPORT.md)

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the
[Code of Conduct](CODE_OF_CONDUCT.md) first. Commits follow
[Conventional Commits](https://www.conventionalcommits.org/).

## License

Licensed under the [Apache License, Version 2.0](LICENSE). © 2026 Vitaly Pesnev.
