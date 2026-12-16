//! Comparing a folder with a manifest.
//!
//! Task owner: `verify-report` (#plan-4). Interfaces are fixed by the v0.1 plan.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::core::manifest::Manifest;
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
        let _ = rows;
        todo!("#plan-4 verify-report")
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
    root: &std::path::Path,
    manifest: &Manifest,
    manifest_path: &std::path::Path,
    mode: Mode,
    exclude: &[String],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Report, CoreError> {
    let _ = (
        root,
        manifest,
        manifest_path,
        mode,
        exclude,
        cancel,
        on_progress,
    );
    todo!("#plan-4 verify-report")
}
