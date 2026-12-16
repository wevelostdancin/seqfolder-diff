# Hashing strategy notes — 2026-12-16

These notes informed [ADR 0002](../adr/0002-hashing-strategy.md) and the v0.1 hashing engine.
They are a record of reasoning and measurements, not a promise of features.

## The question

A full check must decide whether a copy is byte-for-byte identical to what was recorded. Which
hash should v0.1 record, how should it be computed, and what would a “faster” option actually
buy?

## Measurements supplied with the brief

The maintainer measured on an M1 (8 cores, APFS SSD), in memory:

| Operation | Speed |
|---|---:|
| SHA-256, one thread (OpenSSL/hashlib) | 2.42 GB/s |
| BLAKE3, one thread | 1.81 GB/s |
| BLAKE3, all cores | 8.88 GB/s |
| SHA-256 in parallel over 8 independent files | 11.68 GB/s |
| Reading 1 GiB from disk (bypassing the cache) | ~7.1 GB/s |

This is a quick check on one machine, not a product benchmark. The conclusions are what matter:

- SHA-256 is fast on this hardware because it is hardware-accelerated. One thread on 1 TB is
  about 7 minutes of hashing; reading 1 TB from the SSD is about 2.5 minutes.
- Over a 10-gigabit network (1.25 GB/s), 1 TB takes about 13 minutes; hashing is not the
  bottleneck.
- On an HDD (~200 MB/s), 1 TB takes about 1.5 hours; SHA-256 is irrelevant there.
- SHA-256 over several FASTQ files in parallel hits the disk, not the CPU.
- BLAKE3 in one thread is slower than SHA-256 on this machine (SHA-256 is hardware-accelerated).
  BLAKE3 wins when all cores hash one huge file, where ordinary SHA-256 cannot be split.
- **A faster hash cannot beat the disk. Exact verification still reads every byte.**

## The options

### SHA-256, parallel across files — chosen for v0.1

One worker thread per file, a shared queue, standard SHA-256 per file. The manifest stays
compatible with `sha256sum`, and parallel files use all cores while reading. This is the main
practical win and the whole of the v0.1 engine. A single huge file is still hashed by one
thread; that is the accepted limit.

### Block / Merkle manifest — deferred

Split a file into blocks (for example 8 MiB), hash the blocks in parallel, and store the block
hashes plus a root. Benefits: parallelism inside one file, a pointer to the damaged block,
partial re-checking. Costs: the root is **not** the ordinary SHA-256 of the file, so it is a
separate manifest format, and verification needs the block layout. It would be a new optional
mode in a later schema version, not a silent change to the `sha256` mode.

### BLAKE3 — optional future mode, not in v0.1

A real cryptographic hash with 256-bit output and a Merkle tree inside, so one file can use all
cores. It is not a NIST standard; `sha256sum` cannot check it; another tool or our app is needed
to verify it. It would be an explicit second `algorithm` value in the manifest, chosen by the
user and named in the report. Not added in v0.1 because the brief fixes SHA-256 as the only hash
and compatibility is the first goal. The schema's `algorithm` field leaves room for it.

### BLAKE2b — not useful here

Older competitor; about 1.0 GB/s on the measured machine, slower than SHA-256, and it does not
solve the one-file parallelism problem. No reason to add it.

### XXH3 / XXH128 / CRC32C — not proof

Very fast, but not cryptographic. They can only be a quick corruption prefilter; someone can
change data and keep the checksum. Calling such a result “SHA-256 accuracy” would be wrong.
Not used.

### Sampling / “express” check — not in v0.1

Hashing 1–5% of blocks is fast but can miss a local corruption; it is a probabilistic hint, not
proof. A future express mode must be labelled as such and must never produce the same `OK` as a
full check. v0.1 has exactly two confidence levels: fast metadata heuristic and full SHA-256.

### Hash during a copy or import — future

If the app ever copies data or imports an existing `SHA256SUMS`, hashing during that pass avoids
a second read. v0.1 does not copy, and the brief puts copying out of scope. The notes stay here
so a future copy feature starts from the right shape.

## What v0.1 does with this

- Records and verifies SHA-256 only; the digest equals `sha256sum` output for the same bytes.
- Streams each file through a 1 MiB buffer; no data file is loaded into memory.
- Hashes independent files in parallel: a scoped worker pool, a dynamic queue, at most
  `min(available_parallelism, 8, file count)` workers, atomic byte/file counters and an
  `AtomicBool` cancel flag checked after every read.
- Reports real progress: bytes done of total, files done of total, speed and an ETA derived from
  the byte counter and elapsed time. ETA is an estimate; the UI says so.
- Does not promise a speed-up over the disk. The only claims are: use the cores for independent
  files, stream, cancel quickly, do not do extra passes.
- Keeps the trust boundary explicit in UI and reports: fast = metadata heuristic, full = SHA-256
  hashes checked; only full is proof.
- Adds `examples/bench.rs` to re-measure on real hardware on macOS, Linux, and Windows.

## Benchmark harness

`examples/bench.rs` creates synthetic files in a temporary directory (or uses a directory given
on the command line) and measures:

- SHA-256 over a single file (one core);
- SHA-256 over several files with 1, 2, 4, 8 (and the machine default) worker threads;
- the effective throughput in GiB/s (bytes ÷ wall time) and the wall time.

Run it in release mode:

```sh
cargo run --release --example bench -- --files 8 --size-mb 128
cargo run --release --example bench -- --dir /path/to/test/folder --threads 1,2,4,8
```

The harness is a development tool, not a user-facing CLI. It compiles on all CI targets through
`cargo test --all-targets --locked`. Page cache and SSD speed dominate small runs; treat the
numbers as a sanity check on this machine, not as a product benchmark. Cold-cache numbers need
the operating system's cache dropped (not done by the harness, and not done with `sudo` here).

## Local harness results

<!-- HARNESS_RESULTS -->

## Re-checking on real hardware

To decide whether a BLAKE3 mode is worth it, run the harness on macOS, Linux, and Windows on the
target hardware with real folder shapes (many files vs one huge file) and record the numbers
next to the manifest-size and compatibility costs. Only then add a second algorithm as an
explicit, labelled mode. The v0.1 decision does not depend on that outcome.
