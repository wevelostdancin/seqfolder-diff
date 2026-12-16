//! Shared core types: modes, file facts, progress, and errors.

use std::fmt;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

/// How a manifest was recorded, or how a folder is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Path, size, and modification time only. A heuristic, not proof.
    Fast,
    /// Path, size, and SHA-256. The only mode that proves content identity.
    Full,
}

impl Mode {
    /// The lowercase name used in JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Fast => "fast",
            Mode::Full => "full",
        }
    }
}

/// One file as recorded in a manifest or found in a scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Path relative to the chosen root, `/`-separated.
    pub path: String,
    /// File size in bytes.
    pub size: u64,
    /// Modification time in nanoseconds since the Unix epoch (UTC).
    pub mtime_ns: i64,
    /// SHA-256 hex digest; present only in full manifests and for hashed current files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// Progress reported by a long-running core operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// The folder walk is running; `files_found` regular files have been seen so far.
    Scanning { files_found: usize },
    /// Files are being hashed.
    Hashing {
        bytes_done: u64,
        total_bytes: u64,
        files_done: usize,
        total_files: usize,
    },
}

/// Every way a core operation can fail. Messages are meant to be shown to a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    /// The user cancelled the operation. Nothing was written.
    Cancelled,
    /// The chosen root is missing, not a directory, or a directory could not be read.
    Folder { path: PathBuf, message: String },
    /// A file could not be read or inspected.
    File { path: String, message: String },
    /// A file name cannot be represented safely in a manifest.
    UnsupportedPath { path: String, reason: String },
    /// The manifest could not be read, parsed, or validated. The message is complete.
    Manifest(String),
    /// Full verification was asked for a manifest recorded in fast mode.
    NoHashes,
    /// A file's size or modification time changed while it was being hashed.
    ChangedDuringHash { path: String },
    /// A destination exists and the caller did not confirm replacement.
    AlreadyExists(PathBuf),
    /// A file could not be written.
    Io { path: PathBuf, message: String },
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::Cancelled => f.write_str("Cancelled."),
            CoreError::Folder { path, message } => {
                write!(f, "Cannot read folder {}: {message}", path.display())
            }
            CoreError::File { path, message } => write!(f, "Cannot read {path}: {message}"),
            CoreError::UnsupportedPath { path, reason } => {
                write!(f, "Unsupported path {path}: {reason}")
            }
            CoreError::Manifest(message) => f.write_str(message),
            CoreError::NoHashes => f.write_str(
                "This manifest was recorded in fast mode and has no SHA-256 hashes. \
                 Verify in fast mode or record a new full manifest.",
            ),
            CoreError::ChangedDuringHash { path } => write!(
                f,
                "{path} changed while it was being hashed. Nothing was written; try again."
            ),
            CoreError::AlreadyExists(path) => write!(
                f,
                "{} already exists. Choose another name or confirm replacement.",
                path.display()
            ),
            CoreError::Io { path, message } => {
                write!(f, "Cannot write {}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for CoreError {}

/// Converts a file's modification time to signed nanoseconds since the Unix epoch.
///
/// Pre-epoch timestamps are negative; values that do not fit an `i64` are an error.
pub(crate) fn mtime_ns_from_metadata(meta: &std::fs::Metadata) -> Result<i64, String> {
    let modified = meta
        .modified()
        .map_err(|e| format!("modification time is unavailable: {e}"))?;
    match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos())
            .map_err(|_| "modification time is out of range".to_owned()),
        Err(before) => {
            let d = before.duration();
            let ns = i128::from(d.as_secs()) * 1_000_000_000i128 + i128::from(d.subsec_nanos());
            i64::try_from(-ns).map_err(|_| "modification time is out of range".to_owned())
        }
    }
}

/// Why `path` cannot be a manifest path, or `None` when it is safe.
///
/// Manifest paths are relative, `/`-separated UTF-8 strings with no empty, `.` or `..`
/// component, no backslash, no control character, and no drive prefix.
pub(crate) fn path_problem(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return Some("path is empty");
    }
    if path.starts_with('/') || std::path::Path::new(path).is_absolute() {
        return Some("path is absolute");
    }
    if path.contains('\\') {
        return Some("path contains a backslash");
    }
    if path.chars().any(char::is_control) {
        return Some("path contains a control character");
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some("path has a drive prefix");
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Some("path has an empty, '.' or '..' component");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_problem_accepts_relative_paths() {
        assert_eq!(path_problem("reads/sample_R1.fastq.gz"), None);
        assert_eq!(path_problem("a"), None);
        assert_eq!(path_problem(".hidden/file"), None);
    }

    #[test]
    fn path_problem_rejects_unsafe_paths() {
        for bad in [
            "",
            "/abs/path",
            "a\\b",
            "a/../b",
            "./a",
            "a//b",
            "a/",
            "C:/x",
            "C:x",
            "line\nbreak",
            "nul\0byte",
        ] {
            assert!(
                path_problem(bad).is_some(),
                "expected a problem for {bad:?}"
            );
        }
    }

    #[test]
    fn mode_serializes_lowercase() {
        assert_eq!(serde_json::to_string(&Mode::Fast).unwrap(), "\"fast\"");
        assert_eq!(serde_json::to_string(&Mode::Full).unwrap(), "\"full\"");
        assert_eq!(Mode::Fast.as_str(), "fast");
    }

    #[test]
    fn error_messages_name_the_problem() {
        let e = CoreError::AlreadyExists(PathBuf::from("/tmp/x.json"));
        assert!(e.to_string().contains("/tmp/x.json"));
        let e = CoreError::ChangedDuringHash { path: "a/b".into() };
        assert!(e.to_string().contains("a/b"));
        assert!(
            CoreError::NoHashes
                .to_string()
                .contains("no SHA-256 hashes")
        );
    }
}
