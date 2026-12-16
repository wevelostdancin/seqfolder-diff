//! Streaming SHA-256 and a file-level parallel hashing pool.
//!
//! Task owner: `hash-engine` (#plan-2). Interfaces are fixed by the v0.1 plan.

use std::fmt;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// A file to hash and the metadata snapshot it had when it was scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashTarget {
    pub path: PathBuf,
    pub size: u64,
    pub mtime_ns: i64,
}

/// What happened to one target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashOutcome {
    /// The SHA-256 hex digest, lowercase.
    Hashed(String),
    /// The file's size or modification time differs from the target snapshot after hashing.
    Changed,
    /// The file could not be opened, read, or inspected.
    Failed(String),
}

/// A snapshot of the parallel hashing progress.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HashProgress {
    pub bytes_done: u64,
    pub total_bytes: u64,
    pub files_done: usize,
    pub total_files: usize,
}

/// Why a hash operation stopped early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashReadError {
    Cancelled,
    Io(String),
}

impl fmt::Display for HashReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HashReadError::Cancelled => f.write_str("Cancelled."),
            HashReadError::Io(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for HashReadError {}

/// Buffer size per worker; data is streamed, never read whole.
pub const BUFFER_SIZE: usize = 1024 * 1024;

/// The worker count used when the caller passes zero: available parallelism, capped at 8,
/// and never more than the number of files.
pub fn default_threads(file_count: usize) -> usize {
    let _ = file_count;
    todo!("#plan-2 hash-engine")
}

/// Hashes one reader to lowercase hex SHA-256, streaming through a fixed buffer.
pub fn sha256_reader<R: Read + ?Sized>(
    reader: &mut R,
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<String, HashReadError> {
    let _ = (reader, cancel, on_bytes);
    todo!("#plan-2 hash-engine")
}

/// Hashes the targets in parallel with a dynamic work queue.
pub fn sha256_files(
    targets: &[HashTarget],
    threads: usize,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(HashProgress),
) -> Result<Vec<HashOutcome>, HashReadError> {
    let _ = (targets, threads, cancel, on_progress);
    todo!("#plan-2 hash-engine")
}
