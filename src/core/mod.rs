//! Plain-Rust core for SeqFolder Diff.

pub mod hash;
pub mod manifest;
pub mod report;
pub mod scan;
pub mod time;
pub mod types;
pub mod verify;

pub use manifest::{Manifest, create_manifest, load_manifest, save_manifest};
pub use scan::{ScanEntry, ScanResult, scan_folder};
pub use types::{CoreError, FileEntry, Mode, Progress};
pub use verify::{Report, Row, Status, Summary, verify_folder};
