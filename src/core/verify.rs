//! Comparing a folder with a manifest.
//!
//! Task owner: `verify-report` (#plan-4). Interfaces are fixed by the v0.1 plan.

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::core::hash::{HashOutcome, HashTarget, default_threads, sha256_files};
use crate::core::manifest::Manifest;
use crate::core::scan::{ScanEntry, scan_folder};
use crate::core::time::{format_utc, now_ns};
use crate::core::types::{CoreError, FileEntry, Mode, Progress};

/// The verdict for one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// The checked properties match.
    Ok,
    /// The path is in both places but a checked property differs.
    Modified,
    /// A file exists now but was not in the manifest.
    New,
    /// A manifest path is not a regular file in the current scan.
    Missing,
    /// The file exists but could not be read during full verification.
    Unreadable,
}

impl Status {
    /// The word shown in the UI and report.
    pub fn label(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::Modified => "MODIFIED",
            Status::New => "NEW",
            Status::Missing => "MISSING",
            Status::Unreadable => "UNREADABLE",
        }
    }

    /// Whether this status needs attention.
    pub fn is_problem(self) -> bool {
        !matches!(self, Status::Ok)
    }

    /// Sort order for the default "problems first" view: Modified, New, Missing, Unreadable, Ok.
    pub fn sort_rank(self) -> u8 {
        match self {
            Status::Modified => 0,
            Status::New => 1,
            Status::Missing => 2,
            Status::Unreadable => 3,
            Status::Ok => 4,
        }
    }
}

/// One path in a verification report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub status: Status,
    pub recorded: Option<FileEntry>,
    pub current: Option<FileEntry>,
    pub note: Option<String>,
}

/// Counts by status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub ok: usize,
    pub modified: usize,
    pub new: usize,
    pub missing: usize,
    pub unreadable: usize,
}

impl Summary {
    /// Counts the statuses in `rows`.
    pub fn from_rows(rows: &[Row]) -> Summary {
        let mut summary = Summary::default();
        for row in rows {
            match row.status {
                Status::Ok => summary.ok += 1,
                Status::Modified => summary.modified += 1,
                Status::New => summary.new += 1,
                Status::Missing => summary.missing += 1,
                Status::Unreadable => summary.unreadable += 1,
            }
        }
        summary
    }

    /// Total number of rows.
    pub fn total(&self) -> usize {
        self.ok + self.modified + self.new + self.missing + self.unreadable
    }

    /// Number of rows that are not `OK`.
    pub fn problems(&self) -> usize {
        self.modified + self.new + self.missing + self.unreadable
    }
}

/// Applies one hashing outcome to a recorded digest.
///
/// Returns `(status, current sha256, note)`. Factored out so the `Changed` mapping can be tested
/// deterministically: a file changing during a hash cannot be forced on demand through the public
/// verification path.
pub fn classify_hashed(
    recorded: Option<&str>,
    outcome: &HashOutcome,
) -> (Status, Option<String>, Option<String>) {
    match outcome {
        HashOutcome::Hashed(hex) => {
            let matches = recorded.is_some_and(|digest| digest.eq_ignore_ascii_case(hex));
            let status = if matches {
                Status::Ok
            } else {
                Status::Modified
            };
            (status, Some(hex.clone()), None)
        }
        HashOutcome::Changed => (
            Status::Modified,
            None,
            Some("File changed while it was being hashed.".to_owned()),
        ),
        HashOutcome::Failed(message) => (Status::Unreadable, None, Some(message.clone())),
    }
}

/// The result of verifying a folder against a manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub root: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest_created_at: String,
    pub manifest_mode: Mode,
    pub verify_mode: Mode,
    pub generated_at: String,
    pub rows: Vec<Row>,
    pub summary: Summary,
    pub skipped_symlinks: usize,
    pub skipped_special: usize,
    pub hashes_checked: bool,
}

/// Compares `root` with `manifest` in `mode`, returning a report. Writes nothing.
pub fn verify_folder(
    root: &Path,
    manifest: &Manifest,
    manifest_path: &Path,
    mode: Mode,
    exclude: &[String],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Report, CoreError> {
    manifest.validate()?;
    if mode == Mode::Full && manifest.mode == Mode::Fast {
        return Err(CoreError::NoHashes);
    }

    let scan = scan_folder(root, exclude, cancel, on_progress)?;

    let recorded: HashMap<&str, &FileEntry> = manifest
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();
    let current: HashMap<&str, &ScanEntry> = scan
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();

    // A size difference is already `MODIFIED`, so only equal-size paths are hashed.
    let mut hash_paths: Vec<String> = Vec::new();
    if mode == Mode::Full {
        for file in &scan.files {
            if recorded
                .get(file.path.as_str())
                .is_some_and(|entry| entry.size == file.size)
            {
                hash_paths.push(file.path.clone());
            }
        }
    }

    let targets: Vec<HashTarget> = hash_paths
        .iter()
        .map(|path| {
            let file = current[path.as_str()];
            HashTarget {
                path: root.join(path),
                size: file.size,
                mtime_ns: file.mtime_ns,
            }
        })
        .collect();

    let mut hashed: HashMap<String, HashOutcome> = HashMap::new();
    if mode == Mode::Full {
        on_progress(Progress::Hashing {
            bytes_done: 0,
            total_bytes: targets.iter().map(|target| target.size).sum::<u64>(),
            files_done: 0,
            total_files: targets.len(),
        });
        let outcomes = sha256_files(
            &targets,
            default_threads(targets.len()),
            cancel,
            &mut |progress| {
                on_progress(Progress::Hashing {
                    bytes_done: progress.bytes_done,
                    total_bytes: progress.total_bytes,
                    files_done: progress.files_done,
                    total_files: progress.total_files,
                });
            },
        )
        .map_err(|_| CoreError::Cancelled)?;
        for (path, outcome) in hash_paths.into_iter().zip(outcomes) {
            hashed.insert(path, outcome);
        }
    }

    let mut rows = Vec::with_capacity(manifest.entries.len() + scan.files.len());
    for entry in &manifest.entries {
        let Some(file) = current.get(entry.path.as_str()) else {
            rows.push(Row {
                path: entry.path.clone(),
                status: Status::Missing,
                recorded: Some(entry.clone()),
                current: None,
                note: None,
            });
            continue;
        };

        let mut facts = FileEntry {
            path: file.path.clone(),
            size: file.size,
            mtime_ns: file.mtime_ns,
            sha256: None,
        };
        let (status, note) = if file.size != entry.size {
            (Status::Modified, None)
        } else {
            match mode {
                Mode::Fast => (
                    if file.mtime_ns == entry.mtime_ns {
                        Status::Ok
                    } else {
                        Status::Modified
                    },
                    None,
                ),
                Mode::Full => match hashed.get(entry.path.as_str()) {
                    Some(outcome) => {
                        let (status, digest, note) =
                            classify_hashed(entry.sha256.as_deref(), outcome);
                        facts.sha256 = digest;
                        (status, note)
                    }
                    // Defensive: every equal-size path was queued for hashing.
                    None => (Status::Modified, None),
                },
            }
        };
        rows.push(Row {
            path: entry.path.clone(),
            status,
            recorded: Some(entry.clone()),
            current: Some(facts),
            note,
        });
    }

    for file in &scan.files {
        if recorded.contains_key(file.path.as_str()) {
            continue;
        }
        rows.push(Row {
            path: file.path.clone(),
            status: Status::New,
            recorded: None,
            current: Some(FileEntry {
                path: file.path.clone(),
                size: file.size,
                mtime_ns: file.mtime_ns,
                sha256: None,
            }),
            note: None,
        });
    }

    rows.sort_by(|a, b| a.path.cmp(&b.path));

    Ok(Report {
        root: root.to_path_buf(),
        manifest_path: manifest_path.to_path_buf(),
        manifest_created_at: manifest.created_at.clone(),
        manifest_mode: manifest.mode,
        verify_mode: mode,
        generated_at: format_utc(now_ns()),
        summary: Summary::from_rows(&rows),
        rows,
        skipped_symlinks: scan.skipped_symlinks,
        skipped_special: scan.skipped_special,
        hashes_checked: mode == Mode::Full,
    })
}
