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

`examples/bench.rs` is a development tool, not a product CLI. It never modifies source data:
without `--dir` it writes synthetic files into a `tempfile::TempDir` (removed on exit), and with
`--dir` it reads only regular files in that directory (symlinks and other entries are skipped).

Exact CLI (release mode is recommended; debug timings are not representative):

```sh
cargo run --release --example bench -- [OPTIONS]
```

| Option | Meaning | Default |
|---|---|---|
| `--files N` | number of synthetic files to generate (positive integer) | `8` |
| `--size-mb N` | MiB per synthetic file, written in 256 KiB chunks from a fixed pattern | `64` |
| `--dir PATH` | hash existing regular files in `PATH` instead of generating synthetic ones | none |
| `--threads A,B,C` | worker counts to measure; `0` resolves to `default_threads(file count)` | `1,2,4,8,0` |
| `--help`, `-h` | print usage and exit | — |

Both `--option N` and `--option=N` are accepted. Bad or missing values print a friendly error and
exit nonzero; the harness never unwraps user input. When `--dir` is given, `--files` and
`--size-mb` are ignored (a note is printed).

```sh
# synthetic defaults: 8 files x 64 MiB
cargo run --release --example bench --
# synthetic: 4 files x 128 MiB, only two pool sizes
cargo run --release --example bench -- --files 4 --size-mb 128 --threads 1,4
# real folder, all default worker counts (including the machine default)
cargo run --release --example bench -- --dir /path/to/test/folder
```

What is measured:

- **Single stream:** `sha256_reader` on the first file with a fresh `AtomicBool` cancel flag; the
  timer includes `File::open`. This is the one-core reference number without pool overhead.
- **Pool:** `sha256_files` over all files for each requested worker count, with a fresh cancel flag
  and an ignored progress callback. A requested `0` is shown as `0 (default N)` after resolving
  `default_threads(file count)`.
- Every outcome must be `HashOutcome::Hashed`; `Changed`, `Failed(message)`, an API error, or an
  outcome-count mismatch is printed and makes the run exit nonzero.
- Output columns: `threads`, `files`, total `MiB`, `wall (s)` and effective `GiB/s`, where
  throughput = total bytes ÷ wall time, so it includes I/O and pool overhead.

Caveats:

- Synthetic files are freshly written, so the page cache is warm. These numbers measure cached
  reads plus CPU, not a cold disk. A cold-cache number needs the operating system's cache dropped,
  which the harness does not do (and which is not done with `sudo` here).
- With `--dir`, cache warmth depends on the OS and recent activity. Compare like with like: same
  folder shape (many small files vs one huge file), same machine, same cache state.
- This is a sanity check on one machine, not a product benchmark; the in-memory numbers above and
  the harness numbers are different setups.

The harness compiles on all CI targets through `cargo test --all-targets --locked` and passes
`cargo clippy --all-targets --all-features --locked -- -D warnings`.

## Local harness results

Measured 2026-12-16 on the development Mac: Apple M1, 8 cores, 8 GiB RAM, macOS 27.2.1, APFS SSD,
Rust 1.89, release build (`opt-level = 2`, LTO, `codegen-units = 1`). Synthetic files were written
to a `TempDir` and read immediately, so the page cache is warm. Throughput is bytes ÷ wall time
and includes file opening and pool overhead.

Command: `./target/release/examples/bench --files 8 --size-mb 64` (512 MiB total).

| Run | threads | files | MiB | wall (s) | GiB/s |
|---|---:|---:|---:|---:|---:|
| single stream (`sha256_reader`) | 1 | 1 | 64 | 0.044 | 1.43 |
| pool (`sha256_files`) | 1 | 8 | 512 | 0.296 | 1.69 |
| pool (`sha256_files`) | 2 | 8 | 512 | 0.156 | 3.21 |
| pool (`sha256_files`) | 4 | 8 | 512 | 0.086 | 5.81 |
| pool (`sha256_files`) | 8 | 8 | 512 | 0.060 | 8.27 |
| pool (`sha256_files`) | 0 (default 8) | 8 | 512 | 0.062 | 8.07 |

A second run with larger files, `--files 8 --size-mb 256` (2048 MiB total), showed the same shape:

| Run | threads | files | MiB | wall (s) | GiB/s |
|---|---:|---:|---:|---:|---:|
| single stream (`sha256_reader`) | 1 | 1 | 256 | 0.167 | 1.50 |
| pool (`sha256_files`) | 1 | 8 | 2048 | 1.284 | 1.56 |
| pool (`sha256_files`) | 2 | 8 | 2048 | 0.674 | 2.97 |
| pool (`sha256_files`) | 4 | 8 | 2048 | 0.432 | 4.63 |
| pool (`sha256_files`) | 8 | 8 | 2048 | 0.379 | 5.28 |
| pool (`sha256_files`) | 0 (default 8) | 8 | 2048 | 0.428 | 4.67 |

### The backend mattered more than the thread count

The first run, with `sha2` 0.10's default software backend, gave **0.30 GiB/s** for one stream and
**1.53 GiB/s** with eight threads on eight files (0.33 s for 512 MiB). That is an order of
magnitude below the hardware-accelerated number in the brief, and it would make SHA-256 the
bottleneck. Switching the dependency to `sha2` 0.11, whose default build uses the AArch64 SHA-2
extension when the CPU has it (and falls back to software otherwise), produced the tables above:
about **1.4–1.7 GiB/s per stream** and **5–8 GiB/s for the eight-file pool** on the same files.
The difference is the hash implementation, not the app's code. No `unsafe` was added to this
project; the hardware backend lives inside the dependency and is selected at runtime.

What the numbers say for v0.1:

- Parallelising independent files is the large, real win: ~1.6 → 5.3–8.3 GiB/s here. The exact
  factor varies with the file sizes and cache state.
- One stream is ~1.5 GiB/s on this machine (lower than the 2.42 GB/s OpenSSL/hashlib figure in
  the brief, because the library and benchmark differ). A single huge file still uses one core.
- These are warm-cache numbers. Cold disk and network are the limit for real transfers; the
  engine cannot make a full check faster than reading all bytes. The harness does not drop caches.
- Treat these as a sanity check on one machine, not a product benchmark. Re-run on macOS, Linux,
  and Windows hardware with real folder shapes before changing the thread default or adding a
  second algorithm.

## Re-checking on real hardware

To decide whether a BLAKE3 mode is worth it, run the harness on macOS, Linux, and Windows on the
target hardware with real folder shapes (many files vs one huge file) and record the numbers
next to the manifest-size and compatibility costs. Only then add a second algorithm as an
explicit, labelled mode. The v0.1 decision does not depend on that outcome.
