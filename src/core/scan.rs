//! Recursive folder scan: regular files, relative paths, metadata snapshots.
//!
//! The scan never follows symbolic links, includes hidden entries, and returns deterministic
//! path-sorted output. It only reads directory entries and metadata; it never opens a file.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::core::types::{CoreError, Progress, mtime_ns_from_metadata, path_problem};

/// One regular file found by a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanEntry {
    /// Relative path, `/`-separated, from the scanned root.
    pub path: String,
    /// Size in bytes.
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch.
    pub mtime_ns: i64,
}

/// The complete result of scanning a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanResult {
    /// Regular files, sorted by `path`.
    pub files: Vec<ScanEntry>,
    /// Symbolic links skipped (never followed).
    pub skipped_symlinks: usize,
    /// Non-regular entries other than symlinks skipped (sockets, FIFOs, devices, unknown).
    pub skipped_special: usize,
}

/// Walks `root` recursively and returns every regular file with its metadata snapshot.
///
/// `exclude` holds relative `/`-separated paths (for example the manifest file itself) that are
/// skipped before their type is inspected. `cancel` is checked throughout; a set flag returns
/// [`CoreError::Cancelled`]. `on_progress` receives `Progress::Scanning` updates.
pub fn scan_folder(
    root: &Path,
    exclude: &[String],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<ScanResult, CoreError> {
    let metadata = fs::metadata(root).map_err(|e| CoreError::Folder {
        path: root.to_path_buf(),
        message: e.to_string(),
    })?;
    if !metadata.is_dir() {
        return Err(CoreError::Folder {
            path: root.to_path_buf(),
            message: "not a directory".to_owned(),
        });
    }

    let mut scanner = Scanner {
        excluded: exclude.iter().map(String::as_str).collect(),
        cancel,
        on_progress,
        out: ScanResult::default(),
    };
    scanner.walk(root, "")?;
    scanner.out.files.sort_by(|a, b| a.path.cmp(&b.path));
    (scanner.on_progress)(Progress::Scanning {
        files_found: scanner.out.files.len(),
    });
    Ok(scanner.out)
}

struct Scanner<'a> {
    excluded: HashSet<&'a str>,
    cancel: &'a AtomicBool,
    on_progress: &'a mut dyn FnMut(Progress),
    out: ScanResult,
}

impl Scanner<'_> {
    fn walk(&mut self, dir: &Path, prefix: &str) -> Result<(), CoreError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(CoreError::Cancelled);
        }
        let read = fs::read_dir(dir).map_err(|e| CoreError::Folder {
            path: dir.to_path_buf(),
            message: e.to_string(),
        })?;
        for entry in read {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(CoreError::Cancelled);
            }
            let entry = entry.map_err(|e| CoreError::Folder {
                path: dir.to_path_buf(),
                message: e.to_string(),
            })?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                return Err(CoreError::UnsupportedPath {
                    path: name.to_string_lossy().into_owned(),
                    reason: "file name is not valid UTF-8".to_owned(),
                });
            };
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if let Some(reason) = path_problem(&relative) {
                return Err(CoreError::UnsupportedPath {
                    path: relative,
                    reason: reason.to_owned(),
                });
            }
            if self.excluded.contains(relative.as_str()) {
                continue;
            }
            let file_type = entry.file_type().map_err(|e| CoreError::File {
                path: relative.clone(),
                message: e.to_string(),
            })?;
            if file_type.is_symlink() {
                self.out.skipped_symlinks += 1;
            } else if file_type.is_dir() {
                self.walk(&entry.path(), &relative)?;
            } else if file_type.is_file() {
                let metadata = entry.metadata().map_err(|e| CoreError::File {
                    path: relative.clone(),
                    message: e.to_string(),
                })?;
                let mtime_ns =
                    mtime_ns_from_metadata(&metadata).map_err(|message| CoreError::File {
                        path: relative.clone(),
                        message,
                    })?;
                self.out.files.push(ScanEntry {
                    path: relative,
                    size: metadata.len(),
                    mtime_ns,
                });
                let found = self.out.files.len();
                if found == 1 || found % 256 == 0 {
                    (self.on_progress)(Progress::Scanning { files_found: found });
                }
            } else {
                self.out.skipped_special += 1;
            }
        }
        Ok(())
    }
}
