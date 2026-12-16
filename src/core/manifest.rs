//! Manifest schema, building, validation, and atomic saving.
//!
//! Task owner: `manifest-core` (#plan-3). Interfaces are fixed by the v0.1 plan.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path};
use std::process;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::hash::{HashOutcome, HashTarget, default_threads, sha256_files};
use crate::core::scan::scan_folder;
use crate::core::time::now_rfc3339;
use crate::core::types::{CoreError, FileEntry, Mode, Progress, path_problem};

/// The `format` value of every manifest this app writes.
pub const FORMAT: &str = "seqfolder-diff-manifest";
/// The only manifest schema version this app reads and writes.
pub const SCHEMA_VERSION: u32 = 1;
/// The only hash algorithm accepted in a full manifest.
pub const SHA256_ALGORITHM: &str = "sha256";

/// A saved record of one folder: every regular file's path, size, mtime, and (in full mode)
/// SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub schema_version: u32,
    pub created_at: String,
    pub mode: Mode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub algorithm: Option<String>,
    pub entries: Vec<FileEntry>,
}

impl Manifest {
    /// Creates a complete manifest stamped with the current UTC time.
    pub fn new(mode: Mode, entries: Vec<FileEntry>) -> Manifest {
        let algorithm = match mode {
            Mode::Fast => None,
            Mode::Full => Some(SHA256_ALGORITHM.to_owned()),
        };
        Manifest {
            format: FORMAT.to_owned(),
            schema_version: SCHEMA_VERSION,
            created_at: now_rfc3339(),
            mode,
            algorithm,
            entries,
        }
    }

    /// Checks every schema invariant; the message is user-readable.
    pub fn validate(&self) -> Result<(), CoreError> {
        let invalid = |message: String| CoreError::Manifest(message);

        if self.format != FORMAT {
            return Err(invalid(format!(
                "Manifest format '{}' is not '{}'.",
                self.format, FORMAT
            )));
        }
        if self.schema_version != SCHEMA_VERSION {
            return Err(invalid(format!(
                "Unsupported manifest schema version {}.",
                self.schema_version
            )));
        }
        if self.created_at.is_empty() {
            return Err(invalid("Manifest has no creation time.".to_owned()));
        }
        if !is_rfc3339_utc(&self.created_at) {
            return Err(invalid(format!(
                "Manifest creation time '{}' is not an RFC 3339 UTC timestamp (YYYY-MM-DDTHH:MM:SSZ).",
                self.created_at
            )));
        }

        match self.mode {
            Mode::Fast => {
                if let Some(algorithm) = &self.algorithm {
                    return Err(invalid(format!(
                        "A fast manifest must not declare an algorithm, found '{algorithm}'."
                    )));
                }
            }
            Mode::Full => match self.algorithm.as_deref() {
                Some(SHA256_ALGORITHM) => {}
                Some(other) => {
                    return Err(invalid(format!(
                        "A full manifest must use 'sha256', found '{other}'."
                    )));
                }
                None => {
                    return Err(invalid(
                        "A full manifest must declare algorithm 'sha256'.".to_owned(),
                    ));
                }
            },
        }

        let mut seen = HashSet::new();
        for entry in &self.entries {
            if let Some(reason) = path_problem(&entry.path) {
                return Err(invalid(format!(
                    "Manifest path '{}' is unsafe: {reason}.",
                    entry.path
                )));
            }
            if !seen.insert(entry.path.as_str()) {
                return Err(invalid(format!(
                    "Manifest has duplicate path '{}'.",
                    entry.path
                )));
            }
            match self.mode {
                Mode::Fast => {
                    if entry.sha256.is_some() {
                        return Err(invalid(format!(
                            "A fast manifest entry '{}' must not have a sha256 value.",
                            entry.path
                        )));
                    }
                }
                Mode::Full => match entry.sha256.as_deref() {
                    None => {
                        return Err(invalid(format!(
                            "A full manifest entry '{}' is missing its sha256 value.",
                            entry.path
                        )));
                    }
                    Some(digest)
                        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) =>
                    {
                        return Err(invalid(format!(
                            "Manifest entry '{}' has an invalid sha256 value; expected 64 hex characters.",
                            entry.path
                        )));
                    }
                    Some(_) => {}
                },
            }
        }
        for pair in self.entries.windows(2) {
            if pair[0].path >= pair[1].path {
                return Err(invalid(format!(
                    "Manifest entries are not sorted by path: '{}' comes before '{}'.",
                    pair[0].path, pair[1].path
                )));
            }
        }
        Ok(())
    }

    /// Sum of entry sizes in bytes.
    pub fn total_bytes(&self) -> u64 {
        self.entries.iter().map(|entry| entry.size).sum()
    }

    /// Pretty JSON with a trailing newline.
    pub fn to_json(&self) -> String {
        let mut text =
            serde_json::to_string_pretty(self).expect("Manifest serialization cannot fail");
        text.push('\n');
        text
    }

    /// Parses and validates manifest JSON; errors name the problem.
    pub fn from_json(text: &str) -> Result<Manifest, CoreError> {
        let value: Value = serde_json::from_str(text)
            .map_err(|e| CoreError::Manifest(format!("Manifest JSON is invalid: {e}.")))?;
        let object = value
            .as_object()
            .ok_or_else(|| CoreError::Manifest("Manifest JSON must be an object.".to_owned()))?;

        match object.get("format").and_then(Value::as_str) {
            Some(format) if format == FORMAT => {}
            _ => {
                return Err(CoreError::Manifest(format!(
                    "Manifest format is not '{FORMAT}'."
                )));
            }
        }
        match object.get("schema_version") {
            Some(Value::Number(version)) if version.as_u64() == Some(u64::from(SCHEMA_VERSION)) => {
            }
            Some(Value::Number(version)) => {
                return Err(CoreError::Manifest(format!(
                    "Unsupported manifest schema version {version}."
                )));
            }
            Some(other) => {
                return Err(CoreError::Manifest(format!(
                    "Manifest schema_version must be the number {SCHEMA_VERSION}, found {other}."
                )));
            }
            None => {
                return Err(CoreError::Manifest(format!(
                    "Manifest is missing schema_version; expected {SCHEMA_VERSION}."
                )));
            }
        }

        let manifest: Manifest = serde_json::from_value(value).map_err(|e| {
            CoreError::Manifest(format!("Manifest JSON has an invalid shape: {e}."))
        })?;
        manifest.validate()?;
        Ok(manifest)
    }
}

/// Scans (and in full mode hashes) `root` and returns a complete manifest. Writes nothing.
pub fn create_manifest(
    root: &Path,
    mode: Mode,
    exclude: &[String],
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Manifest, CoreError> {
    let scan = scan_folder(root, exclude, cancel, on_progress)?;

    let entries = match mode {
        Mode::Fast => scan
            .files
            .into_iter()
            .map(|file| FileEntry {
                path: file.path,
                size: file.size,
                mtime_ns: file.mtime_ns,
                sha256: None,
            })
            .collect(),
        Mode::Full => {
            let targets: Vec<HashTarget> = scan
                .files
                .iter()
                .map(|file| HashTarget {
                    path: root.join(&file.path),
                    size: file.size,
                    mtime_ns: file.mtime_ns,
                })
                .collect();
            let total_bytes = scan.files.iter().map(|file| file.size).sum();
            let total_files = targets.len();
            (on_progress)(Progress::Hashing {
                bytes_done: 0,
                total_bytes,
                files_done: 0,
                total_files,
            });

            let outcomes = sha256_files(
                &targets,
                default_threads(targets.len()),
                cancel,
                &mut |progress| {
                    (on_progress)(Progress::Hashing {
                        bytes_done: progress.bytes_done,
                        total_bytes: progress.total_bytes,
                        files_done: progress.files_done,
                        total_files: progress.total_files,
                    });
                },
            )
            .map_err(|_| CoreError::Cancelled)?;

            // `sha256_files` returns one outcome per target in target order; `HashOutcome`
            // carries no path, so position is the only way to attach a digest to a file.
            scan.files
                .into_iter()
                .zip(outcomes)
                .map(|(file, outcome)| {
                    let sha256 = match outcome {
                        HashOutcome::Hashed(hex) => Some(hex),
                        HashOutcome::Changed => {
                            return Err(CoreError::ChangedDuringHash { path: file.path });
                        }
                        HashOutcome::Failed(message) => {
                            return Err(CoreError::File {
                                path: file.path,
                                message,
                            });
                        }
                    };
                    Ok(FileEntry {
                        path: file.path,
                        size: file.size,
                        mtime_ns: file.mtime_ns,
                        sha256,
                    })
                })
                .collect::<Result<Vec<_>, CoreError>>()?
        }
    };

    let manifest = Manifest::new(mode, entries);
    manifest.validate()?;
    Ok(manifest)
}

/// Reads, parses, and validates a manifest file. Errors mention the path.
pub fn load_manifest(path: &Path) -> Result<Manifest, CoreError> {
    let text = fs::read_to_string(path).map_err(|e| {
        CoreError::Manifest(format!("Cannot read manifest {}: {e}", path.display()))
    })?;
    match Manifest::from_json(&text) {
        Ok(manifest) => Ok(manifest),
        Err(CoreError::Manifest(message)) => Err(CoreError::Manifest(format!(
            "{}: {message}",
            path.display()
        ))),
        Err(other) => Err(other),
    }
}

/// Validates and atomically saves a manifest. With `overwrite == false`, an existing file is an
/// `AlreadyExists` error and is not touched.
pub fn save_manifest(path: &Path, manifest: &Manifest, overwrite: bool) -> Result<(), CoreError> {
    manifest.validate()?;
    write_atomic(path, manifest.to_json().as_bytes(), overwrite)
}

/// Atomically writes `bytes` to `path` through a temp file in the same directory and a rename.
pub fn write_atomic(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), CoreError> {
    let io_error = |error: std::io::Error, failed_path: &Path| CoreError::Io {
        path: failed_path.to_path_buf(),
        message: error.to_string(),
    };

    if !overwrite && destination_exists(path) {
        return Err(CoreError::AlreadyExists(path.to_path_buf()));
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_metadata = fs::metadata(parent).map_err(|e| io_error(e, path))?;
    if !parent_metadata.is_dir() {
        return Err(CoreError::Io {
            path: path.to_path_buf(),
            message: "parent is not a directory".to_owned(),
        });
    }

    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| CoreError::Io {
            path: path.to_path_buf(),
            message: "destination has no usable file name".to_owned(),
        })?;
    let pid = process::id();

    let mut temporary = None;
    for attempt in 0..u32::MAX {
        let candidate = parent.join(format!(".{name}.tmp-{pid}-{attempt}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                temporary = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(io_error(error, &candidate)),
        }
    }
    let (temp_path, mut file) = temporary.ok_or_else(|| CoreError::Io {
        path: path.to_path_buf(),
        message: "could not create a unique temporary file".to_owned(),
    })?;

    let result = (|| -> Result<(), CoreError> {
        file.write_all(bytes).map_err(|e| io_error(e, &temp_path))?;
        file.sync_all().map_err(|e| io_error(e, &temp_path))?;
        drop(file);
        if !overwrite && destination_exists(path) {
            return Err(CoreError::AlreadyExists(path.to_path_buf()));
        }
        fs::rename(&temp_path, path).map_err(|e| io_error(e, path))
    })();

    if let Err(error) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    #[cfg(unix)]
    {
        use std::fs::File;
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
    }
    Ok(())
}

/// Whether anything, including a dangling symlink, is already at `path`.
fn destination_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// The relative `/`-separated path of `file` inside `root`, when it lies inside; used to exclude
/// the manifest itself from its own scan. `None` when outside or not representable.
pub fn exclusion_for(root: &Path, file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let root_canonical = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let parent = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent_canonical = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let relative_parent = parent_canonical.strip_prefix(&root_canonical).ok()?;

    let mut parts = Vec::new();
    for component in relative_parent.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_str()?.to_owned()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    parts.push(name.to_owned());
    let relative = parts.join("/");
    if path_problem(&relative).is_some() {
        return None;
    }
    Some(relative)
}

/// Suggested manifest file name for `root`: `<name>.seqfolder.json`.
pub fn default_manifest_name(root: &Path) -> String {
    format!("{}.seqfolder.json", root_name(root))
}

/// Suggested report file name for `root`: `<name>.seqfolder-report.txt`.
pub fn default_report_name(root: &Path) -> String {
    format!("{}.seqfolder-report.txt", root_name(root))
}

fn root_name(root: &Path) -> &str {
    root.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("folder")
}

/// `YYYY-MM-DDTHH:MM:SSZ` — the only creation-time form this schema version writes.
fn is_rfc3339_utc(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
    {
        return false;
    }
    bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 4 | 7 | 10 | 13 | 16 | 19) || byte.is_ascii_digit())
}
