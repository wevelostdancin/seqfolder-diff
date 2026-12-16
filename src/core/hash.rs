//! Streaming SHA-256 and a file-level parallel hashing pool.
//!
//! Task owner: `hash-engine` (#plan-2). Interfaces are fixed by the v0.1 plan.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::core::types::mtime_ns_from_metadata;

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
    let parallelism = thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1);
    file_count.clamp(1, 8).min(parallelism)
}

fn lowercase_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// Hashes one reader to lowercase hex SHA-256, streaming through a fixed buffer.
pub fn sha256_reader<R: Read + ?Sized>(
    reader: &mut R,
    cancel: &AtomicBool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<String, HashReadError> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(HashReadError::Cancelled);
        }
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                hasher.update(&buffer[..count]);
                total = total.saturating_add(count as u64);
                on_bytes(total);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(HashReadError::Io(format!("read failed: {error}"))),
        }
    }
    let output = hasher.finalize();
    Ok(lowercase_hex(&output))
}

/// Hashes one target. `None` means cancellation; a failure never panics.
fn hash_one(
    target: &HashTarget,
    cancel: &AtomicBool,
    bytes_done: &AtomicU64,
) -> Option<HashOutcome> {
    let path = &target.path;
    if cancel.load(Ordering::SeqCst) {
        return None;
    }
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) => {
            return Some(HashOutcome::Failed(format!(
                "cannot open {}: {error}",
                path.display()
            )));
        }
    };

    let mut previous = 0u64;
    let digest = match sha256_reader(&mut file, cancel, &mut |total| {
        bytes_done.fetch_add(total.saturating_sub(previous), Ordering::SeqCst);
        previous = total;
    }) {
        Ok(digest) => digest,
        Err(HashReadError::Cancelled) => return None,
        Err(HashReadError::Io(message)) => {
            return Some(HashOutcome::Failed(format!(
                "cannot read {}: {message}",
                path.display()
            )));
        }
    };

    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => {
            return Some(HashOutcome::Failed(format!(
                "cannot inspect {}: {error}",
                path.display()
            )));
        }
    };
    let mtime_ns = match mtime_ns_from_metadata(&metadata) {
        Ok(value) => value,
        Err(message) => {
            return Some(HashOutcome::Failed(format!(
                "cannot inspect {}: {message}",
                path.display()
            )));
        }
    };

    if metadata.len() == target.size && mtime_ns == target.mtime_ns {
        Some(HashOutcome::Hashed(digest))
    } else {
        Some(HashOutcome::Changed)
    }
}

/// Hashes the targets in parallel with a dynamic work queue.
pub fn sha256_files(
    targets: &[HashTarget],
    threads: usize,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(HashProgress),
) -> Result<Vec<HashOutcome>, HashReadError> {
    if targets.is_empty() {
        return Ok(Vec::new());
    }

    let total_files = targets.len();
    let total_bytes = targets
        .iter()
        .fold(0u64, |sum, target| sum.saturating_add(target.size));
    on_progress(HashProgress {
        total_bytes,
        total_files,
        ..HashProgress::default()
    });

    let outcomes = Mutex::new(vec![None; total_files]);
    let next = AtomicUsize::new(0);
    let bytes_done = AtomicU64::new(0);
    let files_done = AtomicUsize::new(0);

    if !cancel.load(Ordering::SeqCst) {
        let worker_count = if threads == 0 {
            default_threads(total_files)
        } else {
            threads.min(total_files).max(1)
        };

        thread::scope(|scope| {
            for _ in 0..worker_count {
                scope.spawn(|| {
                    loop {
                        if cancel.load(Ordering::SeqCst) {
                            break;
                        }
                        let index = next.fetch_add(1, Ordering::SeqCst);
                        if index >= total_files {
                            break;
                        }
                        let Some(outcome) = hash_one(&targets[index], cancel, &bytes_done) else {
                            break;
                        };
                        let mut guard = outcomes.lock().unwrap_or_else(|error| error.into_inner());
                        guard[index] = Some(outcome);
                        drop(guard);
                        files_done.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }

            // The caller's thread monitors: the callback is not `Send`, and keeping it
            // here avoids locking around user code.
            let mut last_report = Instant::now();
            loop {
                if cancel.load(Ordering::SeqCst) || files_done.load(Ordering::SeqCst) >= total_files
                {
                    break;
                }
                if last_report.elapsed() >= Duration::from_millis(50) {
                    on_progress(HashProgress {
                        bytes_done: bytes_done.load(Ordering::SeqCst),
                        total_bytes,
                        files_done: files_done.load(Ordering::SeqCst),
                        total_files,
                    });
                    last_report = Instant::now();
                } else {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        });
    }

    on_progress(HashProgress {
        bytes_done: bytes_done.load(Ordering::SeqCst),
        total_bytes,
        files_done: files_done.load(Ordering::SeqCst),
        total_files,
    });

    if cancel.load(Ordering::SeqCst) {
        return Err(HashReadError::Cancelled);
    }

    let outcomes = outcomes
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    Ok(outcomes
        .into_iter()
        .map(|outcome| {
            outcome.unwrap_or_else(|| {
                HashOutcome::Failed("worker stopped before hashing the file".to_owned())
            })
        })
        .collect())
}
