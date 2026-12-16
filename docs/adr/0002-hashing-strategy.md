# ADR 0002: SHA-256 only in v0.1, parallel across files

- Status: accepted
- Date: 2026-12-16

## Context

The product brief makes SHA-256 the only hash in v0.1 and asks for full-mode hashing with
progress and cancel. Before implementation the maintainer supplied notes on the real cost of a
full check and on the alternatives (BLAKE3, BLAKE2b, XXH3, Merkle block hashes, sampling, and
hashing during a copy). The notes are recorded in
[the hashing strategy research note](../research/2026-12-16-hashing-strategy.md).

The main points:

- A full check has to read every byte; the bottleneck is disk/network I/O, not SHA-256.
- SHA-256 is hardware-accelerated on Apple Silicon and very fast. Parallelising across
  independent files gives the large win; one giant file cannot be split with a standard SHA-256
  digest.
- BLAKE3 is a credible optional future mode (Merkle tree, parallel inside one file), but it is
  not a NIST standard, ordinary `sha256sum` cannot check it, and it would be a second manifest
  algorithm.
- BLAKE2b is slower than SHA-256 on the measured machine; XXH3/CRC32C are not cryptographic and
  can only be a fast prefilter; sampling is not proof; Merkle block manifests are a different
  format.

## Decision

1. **v0.1 records and verifies SHA-256 only.** The digest is the standard SHA-256 of the file and
   is directly comparable with `sha256sum`. A manifest records `mode` and, for full manifests,
   `algorithm: "sha256"`.
2. **Parallelise across files.** A bounded worker pool (`min(available_parallelism, 8, files)`)
   hashes independent files concurrently with a shared queue and atomic byte counters. No custom
   hash function and no per-file Merkle tree in v0.1.
3. **Keep the schema ready for a future algorithm but do not accept one yet.** A reader rejects
   an unknown `algorithm` instead of guessing. Adding BLAKE3 later is a new optional mode, not a
   change of meaning for existing manifests.
4. **Do not add a sampling or “express” mode in v0.1.** The two modes are fast (metadata
   heuristic) and full (SHA-256 proof); a third confidence level would need its own honest copy
   and tests.
5. **Add a benchmark harness** (`examples/bench.rs`) so the thread-count choice and any future
   algorithm can be measured on macOS, Linux, and Windows rather than assumed.
6. **Do not hash during a copy.** v0.1 does not copy data. A future import path (for example,
   consuming an existing `SHA256SUMS`) is the place to avoid an extra pass.

## Consequences

- Full verification is honest about what it proves and compatible with the reference tools.
- A single very large file is hashed on one core. That is an accepted v0.1 limit; the notes
  describe a block/Merkle manifest as the future route if that case matters.
- The manifest format already has an `algorithm` field, so a future optional BLAKE3 mode can be
  added without silently changing the meaning of a `sha256` manifest.
- The benchmark harness is a development tool, not a user-facing CLI. It is compiled on all CI
  targets by `cargo test --all-targets`; results are recorded in the research note.
