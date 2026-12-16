//! Human-readable verification reports.
//!
//! Task owner: `verify-report` (#plan-4). Interfaces are fixed by the v0.1 plan.

use std::path::Path;

use crate::core::types::CoreError;
use crate::core::verify::Report;

/// Formats bytes in IEC units: `0 B`, `999 B`, `1.0 KiB`, `12.3 MiB`, `1.2 GiB`.
pub fn format_bytes(bytes: u64) -> String {
    let _ = bytes;
    todo!("#plan-4 verify-report")
}

/// The short text report for the clipboard: header, counts, every non-OK row, and the meaning
/// of the mode (including whether hashes were checked).
pub fn summary_text(report: &Report) -> String {
    let _ = report;
    todo!("#plan-4 verify-report")
}

/// The full saved report: header, summary, every row with details for non-OK rows, and notes.
pub fn full_report(report: &Report) -> String {
    let _ = report;
    todo!("#plan-4 verify-report")
}

/// Saves a report atomically; `overwrite` works as for manifests.
pub fn save_report(path: &Path, text: &str, overwrite: bool) -> Result<(), CoreError> {
    let _ = (path, text, overwrite);
    todo!("#plan-4 verify-report")
}
