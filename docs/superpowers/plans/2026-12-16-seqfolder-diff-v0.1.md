# SeqFolder Diff v0.1 Implementation Plan

> **For agentic workers:** execute tasks in order; each task owns the files listed in its
> **Files** block. A teammate works only in its own git worktree, never commits, and reports
> back; the lead reviews, integrates, runs the gate, and commits. Steps use checkboxes
> (`- [ ]`) for tracking.

**Goal:** ship v0.1 of SeqFolder Diff: a working native CPUI desktop app that records a
SHA-256 or metadata manifest of a folder, verifies a folder against it, and reports what is
`OK`, `MODIFIED`, `NEW`, `MISSING` or `UNREADABLE`, without ever modifying source data.

**Architecture:** `src/core/*` is plain Rust (no CPUI): `types`, `time`, `scan`, `hash`,
`manifest`, `verify`, `report`. `src/app.rs` is the CPUI immediate-mode state machine; it runs
one background job at a time through `std::sync::mpsc` + `cpui::Waker`, and calls only the core
API. `examples/bench.rs` measures the hashing engine. `tests/acceptance.rs` is the black-box
acceptance suite.

**Tech Stack:** Rust 1.89, edition 2024; CPUI `=0.3.0`; `serde` + `serde_json` (manifest JSON);
`sha2` (SHA-256); `tempfile` (dev-only tests). No async runtime, no database, no network.

**Spec:** [docs/superpowers/specs/2026-12-16-seqfolder-diff-v0.1-design.md](../specs/2026-12-16-seqfolder-diff-v0.1-design.md)

## Global Constraints

- CPUI stays pinned `=0.3.0`; never upgrade without an ADR. Rust 1.89, edition 2024.
- Never modify, move, or delete user data; the only writes are the manifest/report the user
  chooses to save (atomic, overwrite-confirmed).
- SHA-256 is the only hash in v0.1. No BLAKE3/block/sampling modes.
- No network, database, telemetry, server, async runtime, or user-facing CLI.
- Read files as streams with a fixed buffer; no data file is ever loaded wholly into memory.
- Manifest paths: relative, UTF-8, `/` separators, no absolute/`.`/`..`/`\`/control characters.
- `mtime_ns` is signed nanoseconds since the Unix epoch; all human display is UTC.
- Core code (`src/core`) must not import CPUI. UI code must not own comparison rules.
- Teammates: provider `polza`, model `tencent/hy4-flash@provider=tencent/fp8`, reasoning effort
  `max`; separate git worktree `.worktrees/<name>`; never commit/push/PR. The lead integrates
  and commits with `type(scope): #plan-N ...` (see the task IDs below).
- Use `cargo fmt`, `cargo clippy --all-targets --all-features --locked -- -D warnings`, and
  `cargo test --all-targets --locked`; the full gate is `make check`.
- Commit only explicit paths; never `git add -A` / `git add .`; no `--no-verify`.

## Review Focus

1. **A file changes while being hashed** (size or mtime after the scan snapshot): manifest
   creation must abort and write nothing; full verification must mark it `MODIFIED`, never `OK`.
2. **Manifest inside the scanned folder**: it must never become a manifest entry or a `NEW`
   row; re-recording over an old manifest must not include that old file.
3. **Cancellation / I/O error mid-run**: no partial manifest, existing destination unchanged,
   quick return; cancel from a progress callback and a pre-set flag must both work.
4. **Mode honesty**: a fast manifest cannot be full-verified; a full manifest verified in fast
   mode must say hashes were not checked; a report never says hashes were checked when they
   were not.
5. **Hostile file shapes**: empty folder, zero-byte file, symlink to a directory/file (never
   followed), unreadable file, non-UTF-8/control-character/backslash names — no panic, clear
   error or honest status.
6. **Overwrite guard**: existing manifest/report is untouched when `overwrite == false`; temp
   files are cleaned up; an interrupted write cannot leave a half-written manifest at the
   destination path.
7. **Time and path edges**: pre-epoch mtime, leap day, epoch 0, `..`/absolute manifest paths,
   duplicate entries, missing/wrong `schema_version`, mixed-case hex.

---

### Task 0 — Design, hashing notes and plan (`#plan-0`)

**Files:** `docs/superpowers/specs/2026-12-16-seqfolder-diff-v0.1-design.md`,
`docs/superpowers/plans/2026-12-16-seqfolder-diff-v0.1.md`,
`docs/adr/0002-hashing-strategy.md`, `docs/research/2026-12-16-hashing-strategy.md`,
`docs/README.md`.

- [x] Design records the decisions and the acceptance mapping.
- [x] Hashing notes record the maintainer's measurements, the options, and what v0.1 does.
- [x] Plan has `#plan-0` … `#plan-7` task IDs (the commit hook requires a plan for `#plan-N`).
- [x] Commit: `docs: #plan-0 зафиксировать проект v0.1 и заметки о хешировании`.

### Task 1 — Foundation: deps, core types, time, scan, interfaces (`#plan-1`)

**Files:**
- Modify: `Cargo.toml`, `Cargo.lock`
- Create: `src/lib.rs`, `src/core/mod.rs`, `src/core/types.rs`, `src/core/time.rs`,
  `src/core/scan.rs`, plus stub interfaces for `hash.rs`, `manifest.rs`, `verify.rs`,
  `report.rs` (signatures from this plan, bodies `todo!()` until their task lands)
- Create: `tests/core_scan.rs`, `tests/core_time.rs`, `tests/core_types.rs`

**Interfaces (exact, used by every later task):**

```rust
// src/core/types.rs
pub enum Mode { Fast, Full }                     // serde: "fast" | "full"
pub struct FileEntry { pub path: String, pub size: u64, pub mtime_ns: i64,
                       pub sha256: Option<String> }
pub enum Progress {
    Scanning { files_found: usize },
    Hashing { bytes_done: u64, total_bytes: u64, files_done: usize, total_files: usize },
}
pub enum CoreError {
    Cancelled,
    Folder { path: PathBuf, message: String },
    File { path: String, message: String },
    UnsupportedPath { path: String, reason: String },
    Manifest(String),
    NoHashes,
    ChangedDuringHash { path: String },
    AlreadyExists(PathBuf),
    Io { path: PathBuf, message: String },
}

// src/core/time.rs
pub fn now_ns() -> i64;
pub fn now_rfc3339() -> String;          // "2026-12-16T11:14:05Z"
pub fn format_rfc3339(ns: i64) -> String;
pub fn format_utc(ns: i64) -> String;    // "2026-12-16 11:14:05 UTC"

// src/core/scan.rs
pub struct ScanEntry { pub path: String, pub size: u64, pub mtime_ns: i64 }
pub struct ScanResult { pub files: Vec<ScanEntry>, pub skipped_symlinks: usize,
                        pub skipped_special: usize }
pub fn scan_folder(root: &Path, exclude: &[String], cancel: &AtomicBool,
                   on_progress: &mut dyn FnMut(Progress)) -> Result<ScanResult, CoreError>;
```

**Rules to implement in scan:**
- `fs::metadata(root)` must be a directory, else `CoreError::Folder`.
- Recursive `read_dir`; `DirEntry::file_type()` decides: symlink → `skipped_symlinks += 1`
  (never followed), directory → recurse, regular file → entry with `entry.metadata()` size and
  `mtime_ns`, other → `skipped_special += 1`.
- Hidden entries are included. Relative paths join names with `/`. Excluded relative paths are
  skipped before type handling (so an excluded directory is skipped wholly).
- Names must be valid UTF-8, no backslash, no control characters; otherwise
  `UnsupportedPath`. `mtime` conversion: `metadata.modified()`; handle pre-epoch as negative
  ns, error on out-of-range (`File`).
- Sort `files` by `path`. Call `on_progress(Progress::Scanning { files_found })` on the first
  file, then at most every 256 files, and once at the end. Check `cancel` in the walk.
- `time`: Hinnant civil-from-days algorithm; UTC only. Test epoch 0, 2024-02-29 12:00:00Z,
  2026-12-16 11:14:05Z, a pre-epoch value and a date with a 23:59:59 boundary.

**Test list:** scan a nested temp dir (sorts paths, hidden included, sizes/mtimes); symlink
file+dir skipped and counted (use `std::os::unix::fs::symlink` on Unix; `std::os::windows::fs::symlink_dir/file`
on Windows; guard with `#[cfg(unix)]` / `#[cfg(windows)]`); exclude a file and a directory;
empty dir; root missing/file → `Folder`; cancel flag → `Cancelled`; invalid manifest-free path
names (backslash on Unix) → `UnsupportedPath`; time formatting vectors.

**Commit sequence:** `test(core): #plan-1 ...` then `feat(core): #plan-1 ...`.

### Task 2 — Hashing engine (`#plan-2`)

**Files:** `src/core/hash.rs`, `tests/core_hash.rs` (owner: teammate `hash-engine`).
Do not touch other files except this task's own tests.

```rust
pub struct HashTarget { pub path: PathBuf, pub size: u64, pub mtime_ns: i64 }
pub enum HashOutcome { Hashed(String), Changed, Failed(String) }
pub struct HashProgress { pub bytes_done: u64, pub total_bytes: u64,
                          pub files_done: usize, pub total_files: usize }
pub enum HashReadError { Cancelled, Io(String) }   // Display + Error
pub const BUFFER_SIZE: usize = 1024 * 1024;
pub fn default_threads(file_count: usize) -> usize; // min(available_parallelism, 8, n), >=1
pub fn sha256_reader<R: Read + ?Sized>(reader: &mut R, cancel: &AtomicBool,
        on_bytes: &mut dyn FnMut(u64)) -> Result<String, HashReadError>;
pub fn sha256_files(targets: &[HashTarget], threads: usize, cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(HashProgress)) -> Result<Vec<HashOutcome>, HashReadError>;
```

- `sha256_reader`: fixed buffer, `Sha256::update`, lowercase hex; `on_bytes` gets cumulative
  bytes after each read; check cancel before each read; map I/O error to `HashReadError::Io`.
- `sha256_files`: dynamic shared queue (not a static split); `std::thread::scope`; each worker
  opens one file, hashes it, updates shared atomic byte/file counters; after EOF re-stats
  (`symlink_metadata`) and compares `size` and `mtime_ns` with the target snapshot → `Hashed` /
  `Changed`; open/read/stat failure → `Failed(message)`. A worker that sees cancel stops.
  Monitor loop calls `on_progress` at start, about every 50 ms, and once at the end; return
  `Err(Cancelled)` if cancelled (discard outcomes). Handle poisoned mutexes via
  `unwrap_or_else(|e| e.into_inner())`. `threads == 0` → `default_threads`; clamp to target
  count; empty targets → `Ok(vec![])`.
- No `unwrap`/`expect` on I/O in non-test code. Do not read the whole file.

**Tests:** NIST SHA-256 vectors (empty, `abc`, the 56-byte two-block vector, one million `a`
if fast enough); `sha256_reader` with a custom `Read` that sets cancel after the first chunk →
`Cancelled`; progress cumulative & final bytes; parallel result equals sequential for several
files; thread counts 1, 2, 4, 8 give the same digests; a wrong snapshot mtime/size → `Changed`;
missing file → `Failed` (no panic); pre-set cancel → `Cancelled`; cancel from the first
`on_progress` callback → `Cancelled`; zero-byte file; a large-ish (~8 MiB) file hashes correctly.
Optionally cross-check one vector with `sha2` itself (not circular for the algorithm, only for
hex plumbing).

**Commit sequence:** `test(core): #plan-2 ...` then `feat(core): #plan-2 ...`.

### Task 3 — Manifest build, JSON, atomic save (`#plan-3`)

**Files:** `src/core/manifest.rs`, `tests/core_manifest.rs` (owner: teammate `manifest-core`).
Depends on Task 1 and Task 2 interfaces.

```rust
pub const FORMAT: &str = "seqfolder-diff-manifest";
pub const SCHEMA_VERSION: u32 = 1;
pub struct Manifest { pub format: String, pub schema_version: u32, pub created_at: String,
                      pub mode: Mode, pub algorithm: Option<String>, pub entries: Vec<FileEntry> }
impl Manifest {
    pub fn new(mode: Mode, entries: Vec<FileEntry>) -> Manifest; // now, sha256 for Full
    pub fn validate(&self) -> Result<(), CoreError>;
    pub fn total_bytes(&self) -> u64;
    pub fn to_json(&self) -> String;                  // pretty + trailing newline
    pub fn from_json(text: &str) -> Result<Manifest, CoreError>;
}
pub fn create_manifest(root: &Path, mode: Mode, exclude: &[String], cancel: &AtomicBool,
                       on_progress: &mut dyn FnMut(Progress)) -> Result<Manifest, CoreError>;
pub fn load_manifest(path: &Path) -> Result<Manifest, CoreError>;
pub fn save_manifest(path: &Path, manifest: &Manifest, overwrite: bool) -> Result<(), CoreError>;
pub fn write_atomic(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), CoreError>;
pub fn exclusion_for(root: &Path, file: &Path) -> Option<String>;
pub fn default_manifest_name(root: &Path) -> String;  // "<name>.seqfolder.json"
pub fn default_report_name(root: &Path) -> String;    // "<name>.seqfolder-report.txt"
```

- `create_manifest`: `scan_folder`; fast → entries without hashes; full → build `HashTarget`s
  from the scan, call `sha256_files` with `default_threads`, emit
  `Progress::Hashing{0,total,0,total_files}` first and wrap the callback; `Hashed` → sha256
  `Some(hex)`; `Changed` → `Err(ChangedDuringHash { path })`; `Failed(m)` → `Err(File { path, message: m })`;
  `Cancelled` → `Err(Cancelled)`. `Manifest::new` + validate. Never write from here.
- JSON: `serde_json`; `algorithm` omitted for fast, `Some("sha256")` for full; `sha256` omitted
  when `None`. `from_json` first parses `serde_json::Value` to check `format` and
  `schema_version` (unknown version → a message naming it), then deserializes and validates.
  `validate`: format, version, created_at non-empty, mode↔algorithm↔sha256 consistency,
  sha256 64 hex chars (either case), path safety and uniqueness, no duplicates.
- `write_atomic`: destination exists + `!overwrite` → `AlreadyExists`; parent must exist and be
  a directory; write to a create-new temp file in the same directory (`.<name>.tmp-<pid>-<n>`),
  `write_all`, `sync_all`, rename over destination; remove temp on every failure; after writing
  the temp re-check the destination when `!overwrite`; `#[cfg(unix)]` best-effort fsync of the
  parent directory. Windows `fs::rename` replaces the destination.
- `exclusion_for(root, file)`: canonicalize root and the file's parent (if they exist), strip
  the root prefix, convert components to `/`-joined UTF-8, validate, return `Some(relative)`.
  Never return a path that escapes the root. Test macOS `/var`→`/private/var` style aliasing
  using a symlinked temp root where available.
- `load_manifest` errors mention the manifest path and the reason. `save_manifest` validates
  before writing and serialises `to_json()`.

**Tests:** fast + full create (compare digest with `sha256_reader`); entries sorted; manifest
with manifest path excluded (pass exclusion); full create on empty folder; `to_json` →
`from_json` round-trip (full and fast); invalid cases (wrong format/version, fast with hash,
full without hash, bad hex, duplicate path, absolute/`..`/backslash path, non-string fields);
`save_manifest` new file, existing + `overwrite=false` → `AlreadyExists` and bytes unchanged,
`overwrite=true` replaces, no `.tmp-*` left; missing parent → error; `load_manifest` of missing
file; `exclusion_for` inside/outside/equal; default names.

**Commit sequence:** `test(core): #plan-3 ...` then `feat(core): #plan-3 ...`.

### Task 4 — Verification and reports (`#plan-4`)

**Files:** `src/core/verify.rs`, `src/core/report.rs`, `tests/core_verify.rs`,
`tests/core_report.rs` (owner: teammate `verify-report`).

```rust
pub enum Status { Ok, Modified, New, Missing, Unreadable } // label(), is_problem(), sort_rank()
pub struct Row { pub path: String, pub status: Status,
                 pub recorded: Option<FileEntry>, pub current: Option<FileEntry>,
                 pub note: Option<String> }
pub struct Summary { pub ok: usize, pub modified: usize, pub new: usize,
                     pub missing: usize, pub unreadable: usize }
pub struct Report { pub root: PathBuf, pub manifest_path: PathBuf,
                    pub manifest_created_at: String, pub manifest_mode: Mode,
                    pub verify_mode: Mode, pub generated_at: String, pub rows: Vec<Row>,
                    pub summary: Summary, pub skipped_symlinks: usize,
                    pub skipped_special: usize, pub hashes_checked: bool }
pub fn verify_folder(root: &Path, manifest: &Manifest, manifest_path: &Path, mode: Mode,
        exclude: &[String], cancel: &AtomicBool,
        on_progress: &mut dyn FnMut(Progress)) -> Result<Report, CoreError>;

// src/core/report.rs
pub fn format_bytes(bytes: u64) -> String;
pub fn summary_text(report: &Report) -> String;
pub fn full_report(report: &Report) -> String;
pub fn save_report(path: &Path, text: &str, overwrite: bool) -> Result<(), CoreError>;
```

- `verify_folder`: validate manifest; `mode == Full && manifest.mode == Fast` → `NoHashes`;
  `scan_folder`; fast compares size+mtime exactly; full compares size then SHA-256 only for
  equal-size files (batch them through `sha256_files`; emit `Progress::Hashing`); `Hashed` →
  compare hex case-insensitively; `Changed` → `Modified` + note “File changed while it was being
  hashed.”; `Failed(msg)` → `Unreadable` + note `msg`; missing manifest path → `Missing`;
  current-only path → `New`; rows sorted by path; summary; `hashes_checked = mode == Full`;
  `generated_at = time::format_utc(now_ns())`. `recorded`/`current` facts: current sha256 is
  `Some` only when it was actually computed; a size-different `Modified` has `current.sha256 =
  None`. `skipped_symlinks/special` from the scan.
- `report.rs`: `format_bytes` IEC (B, KiB, MiB, GiB, TiB; B values are integers; 1 decimal
  below 100, 0 above). `summary_text`: header with folder, manifest, recorded, checked, mode + hashes
  checked line; counts; every non-OK row (`MODIFIED  path` style, `UNREADABLE` aligned); all-OK
  message; skipped line if any; plain-language meaning of the mode. `full_report`: header +
  summary + every row (non-OK with recorded/current details, notes) + notes. Never state that
  hashes were checked when `hashes_checked == false`. `save_report` = `write_atomic`.
- **UI-facing text guarantees** (tests assert; exact wording agreed at integration): full reports
  contain `Hashes checked: yes — SHA-256 (full check).`; fast reports contain
  `Hashes were NOT checked — fast check compares size and modification time only (heuristic,
  not proof).` (and, for a full manifest verified fast, `The manifest contains SHA-256 values,
  but they were not compared.`); report includes manifest path and mode; every non-OK path
  appears in the summary; `hashes_checked=false` never says `hashes checked` (case-insensitive
  check for the positive phrase).
- `Status::label()`: `OK`, `MODIFIED`, `NEW`, `MISSING`, `UNREADABLE`; `sort_rank`: Modified 0,
  New 1, Missing 2, Unreadable 3, Ok 4 (problems first); `is_problem()` = not Ok.
- **Test list:** the brief's central scenario (unchanged → all OK in fast and full; change one
  byte, add one, remove one → exactly those statuses, rest OK); full ignores mtime (copy with
  new mtime → OK); fast flags mtime change; full manifest in fast mode → hashes_checked false;
  fast manifest in full mode → `NoHashes`; unreadable file (cfg unix chmod 000; restore
  permissions in cleanup) → `Unreadable`; changed-during-hash via a target whose recorded mtime
  is wrong is hard to force through `verify_folder` — cover the mapping in a unit test of the
  outcome handler or set the file's mtime between scan and hash only if deterministic, else
  test `HashOutcome` mapping in a helper; new file with same name as removed file; empty folder;
  report contents for all five statuses; `format_bytes` boundaries; summary with all OK; save
  report overwrite guard.

**Commit sequence:** `test(core): #plan-4 ...` then `feat(core): #plan-4 ...`.

### Task 5 — CPUI application (`#plan-5`) — lead

**Files:** `src/main.rs`, `src/app.rs`, `src/theme.rs`, optional `tests/app_state.rs`.
No changes to core except what integration reveals (then a separate fix task).

- Build `App` state: `Screen { Record, Verify }`; record state (folder text, mode, stage, saved
  summary), verify state (folder text, manifest text, loaded manifest, mode, result, filter,
  sort, search, selected path), one `ActiveJob` (kind, cancel `Arc<AtomicBool>`, `Receiver<JobEvent>`,
  started/hash start times, latest `Progress`), dialogs (`overwrite manifest`, `overwrite
  report`, `close while running` optional), error banner, toast state.
- `App::update` drains job events (non-blocking `try_recv`), updates speed/ETA from the latest
  progress, handles `Finished`, and keeps the default quit-when-no-windows behaviour.
  `spawn_record_job` computes exclusion, runs `create_manifest` then `save_manifest` (overwrite
  from the confirmation), sends `Recorded`/`Failed`. `spawn_verify_job` runs `verify_folder`.
- Theme: custom light/dark themes (ink/teal, readable contrast), dark rail theme used through
  `ui.with_theme`; brand mark; sidebar `sidebar_item`s; read-only footer. Window 1180×780,
  min 1000×680, title "SeqFolder Diff".
- Record screen: path field + Choose folder… + drop support; mode cards (clickable
  `children_with_response` + real `radio` for keyboard) with honest descriptions; `Create
  manifest…` → save dialog → overwrite confirmation if needed → job; progress (stage, files,
  bytes, speed, ETA, bar, Cancel); saved view (`Manifest saved`, path, stats, `Verify this
  folder →`, `Record another`); inline error alert.
- Verify screen: folder and manifest fields + choose buttons; drop routing (dir → folder, file
  → manifest; load+validate immediately); manifest summary card; mode choice (full disabled with
  reason for fast manifest; default = manifest mode); `Verify folder`; progress; result view
  (count tiles as filters, search, virtualized sortable table with status pills, details
  inspector, Copy summary, Save report…, Verify again, New check); overwrite confirmation and
  report-inside-root warning; toast confirmations.
- Accessibility: real widgets for all actions; status shown as icon + word + colour; sortable
  table headers; selection by click/arrow keys; focus order; no colour-only meaning.
- `App::ui` must never block: manifest loading in response to a chosen file is the only
  synchronous read (small file); verify job loads manifest before spawning. No I/O in `ui`
  except dialog results and small manifest parse. `spawn` returns immediately.
- Add an offscreen screenshot smoke test if practical (`cpui::Offscreen` + `Context`): render
  the empty record screen, verify screen and result screen to PNG under `target/screens/` for
  visual review; do not commit screenshots. Check console/panic absence.

### Task 6 — QA, benchmark, docs (`#plan-6`) — teammates + lead

**Files:** `tests/acceptance.rs` (owner: teammate `acceptance-qa`), `examples/bench.rs` (owner:
teammate `bench-docs`), `docs/research/2026-12-16-hashing-strategy.md` (fill results),
`README.md`, `CHANGELOG.md`, `ROADMAP.md`, `docs/README.md`,
`docs/release-notes/v0.1.0.md`, `CONTRIBUTING.md` if needed.

- `tests/acceptance.rs`: black-box only through the public core API (no UI); covers every
  product-brief acceptance criterion that is testable: central scenario, SHA-256 equals
  `shasum -a 256` output (Unix; skip gracefully if command missing), unchanged both modes,
  source snapshot unchanged, streaming/progress/cancel on a large file, manifest+report saved,
  no silent overwrite, invalid manifest, symlinks/hidden/unreadable, path inside root.
  Use `tempfile::TempDir`; no committed fixtures. Written from the spec, independent of the
  implementation.
- `examples/bench.rs`: CLI args `--files N`, `--size-mb N`, `--dir PATH`, `--threads 1,2,4,8`;
  default creates N synthetic files in a tempdir; measures single-file SHA-256 and multi-file
  pool for each thread count via `sha256_files`; prints throughput GiB/s and wall time. Run it
  on this machine and put the numbers into the research note (replace `<!-- HARNESS_RESULTS -->`).
  Record hardware, warm-cache caveat, date.
- Docs: README status → working v0.1, quick start, what it does, modes, manifest format,
  limits, how to verify with `sha256sum`; CHANGELOG Added/Changed for v0.1; ROADMAP current
  stage; docs/README links; release notes `v0.1.0` with acceptance checklist and honest manual
  test record (macOS run, Linux/Windows what was actually run).
- CI: ensure `cargo test --all-targets --locked` builds the example; add a short
  `workflow_dispatch` bench job only if cheap and safe; do not weaken checks.

### Task 7 — Final verification and fixes (`#plan-7`) — lead

- Integrate every task into `main` (worktree diffs reviewed line by line), run
  `make check`, acceptance tests, `cargo test --release` if useful, clippy, fmt.
- Run the app (macOS): record a manifest on a generated test folder, verify unchanged, change
  one file, add one, remove one, verify → exactly the expected statuses; cancel a large run;
  overwrite confirmation; report copy/save; inspect details; drag/drop if possible.
- Fresh independent reviews: code review (correctness, atomic writes, error handling, safety),
  adversarial QA (try to break the acceptance criteria), UX/screenshot review. Fix every
  Critical/Important finding; re-run the gate; record the results.
- Confirm all `TODO: #plan-*` markers are gone; confirm no source data was modified; confirm
  docs and plan checkboxes are truthful.
- Final report: what was built, evidence (commands + outputs), how to run, honest limits and
  what could not be verified here.

## Execution record (2026-12-16)

Status: tasks #plan-0 … #plan-6 are implemented on `main`; #plan-7 verification was carried out
on macOS with the limits recorded in the release notes.

- All commits carry the plan ID. Final gate: `make check` → `ALL CHECKS PASSED (check)` on
  macOS — **125 passed, 0 failed, 1 ignored** (the ignored test is the opt-in
  `render_review_screens` visual-review renderer).
- As-built notes (where the implementation differs from the task text):
  - `tests/core_time.rs` / `tests/core_types.rs` were not created; those tests are unit tests
    in `src/core/time.rs` and `src/core/types.rs`. Scan tests are in `tests/core_scan.rs`.
  - `verify.rs` exposes `classify_hashed` so the Changed-during-hash mapping is tested
    deterministically without forcing a race.
  - `sha2` is 0.11 (hardware backends) after the benchmark; see the hashing notes for numbers.
  - `format_bytes` uses integers for B, one decimal below 100 and zero above; report wording is
    the exact contract recorded in Task 4.
  - UI tests live in `src/app.rs` (`#[cfg(test)]`); `render_review_screens` is ignored by
    default. `docs/images/` holds the two screenshots linked from the README.
  - Manifest validation also checks sorted entries and the RFC 3339 UTC `created_at` form.
  - Manifest loading and report formatting/saving are background tasks; `App::ui` does only
    quick metadata checks. Cancel is disabled once the atomic manifest save begins.
  - `make bench` was added; the CI workflow is unchanged.
- Verification actually run: `make check`; `cargo check --all-targets --locked` for
  `x86_64-unknown-linux-gnu` and `x86_64-pc-windows-gnu` (on the integrated tree before the
  final review fixes); the real macOS app driven through
  accessibility (record → verify → all clear → 3 problems → copy summary → save report →
  overwrite confirmations → 568 MiB progress and cancel); 6.1 MB peak RSS for a 568 MiB hash;
  two visual review passes; independent core and app code reviews (findings fixed above and in
  the release notes). GitHub Actions CI on PR #1 is green on Ubuntu, macOS and Windows
  (run 49780687451); the Windows run required a test-only `set_times` write-handle fix
  (`e85f4bb`). Still not run here: a manual desktop test on Linux and Windows — see the release
  notes' “still to do” note and maintainer checklist.
- Known limitation: the overwrite guard has the usual small TOCTOU window between its final
  existence check and the atomic rename (documented in the release notes).
