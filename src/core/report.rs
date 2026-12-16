//! Human-readable verification reports.
//!
//! Task owner: `verify-report` (#plan-4). Interfaces are fixed by the v0.1 plan.

use std::path::Path;

use crate::core::manifest::write_atomic;
use crate::core::time::format_utc;
use crate::core::types::{CoreError, FileEntry, Mode};
use crate::core::verify::{Report, Row};

const FULL_SENTENCE: &str = "Hashes checked: yes — SHA-256 (full check).";
const FAST_SENTENCE: &str = "Hashes were NOT checked — fast check compares size and modification time only (heuristic, not proof).";
const FAST_FULL_MANIFEST_SENTENCE: &str =
    "The manifest contains SHA-256 values, but they were not compared.";
const UNCHANGED_NOTE: &str = "Source data was not modified; the manifest was read only.";

/// Formats bytes in IEC units: `0 B`, `999 B`, `1.0 KiB`, `12.3 MiB`, `1.2 GiB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes == 0 {
        return "0 B".to_owned();
    }
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 100.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// The short text report for the clipboard: header, counts, every non-OK row, and the meaning
/// of the mode (including whether hashes were checked).
pub fn summary_text(report: &Report) -> String {
    let mut text = preamble(report);
    text.push_str("\n\n");
    text.push_str(&notes(report));
    text.push('\n');
    text
}

/// The full saved report: header, summary, every row with details for non-OK rows, and notes.
pub fn full_report(report: &Report) -> String {
    let mut text = preamble(report);
    text.push_str("\n\nRows:");
    for row in &report.rows {
        text.push('\n');
        text.push_str(&format!("{:<10} {}", row.status.label(), row.path));
        if row.status.is_problem() {
            match &row.recorded {
                Some(entry) => text.push_str(&format!("\n  recorded: {}", entry_detail(entry))),
                None => text.push_str("\n  recorded: n/a"),
            }
            match &row.current {
                Some(entry) => text.push_str(&format!("\n  current:  {}", entry_detail(entry))),
                None => text.push_str("\n  current:  n/a"),
            }
            if let Some(note) = &row.note {
                text.push_str(&format!("\n  note: {note}"));
            }
        }
    }
    text.push_str("\n\n");
    text.push_str(&notes(report));
    text.push('\n');
    text
}

/// Saves a report atomically; `overwrite` works as for manifests.
pub fn save_report(path: &Path, text: &str, overwrite: bool) -> Result<(), CoreError> {
    write_atomic(path, text.as_bytes(), overwrite)
}

fn mode_sentence(report: &Report) -> String {
    // The honesty claim follows the flag that verification actually sets, not the requested
    // mode: a Report can never claim hashes were checked when `hashes_checked` is false.
    if report.hashes_checked {
        FULL_SENTENCE.to_owned()
    } else {
        let mut text = FAST_SENTENCE.to_owned();
        if report.manifest_mode == Mode::Full {
            text.push('\n');
            text.push_str(FAST_FULL_MANIFEST_SENTENCE);
        }
        text
    }
}

fn header(report: &Report) -> String {
    format!(
        "SeqFolder Diff verification report\n\
         Folder:   {}\n\
         Manifest: {}\n\
         Recorded: {} ({} manifest)\n\
         Checked:  {} ({} check)\n\
         Mode:     {}\n\
         {}",
        report.root.display(),
        report.manifest_path.display(),
        report.manifest_created_at,
        report.manifest_mode.as_str(),
        report.generated_at,
        report.verify_mode.as_str(),
        report.verify_mode.as_str(),
        mode_sentence(report),
    )
}

fn counts(report: &Report) -> String {
    let summary = &report.summary;
    format!(
        "Counts: {} OK, {} MODIFIED, {} NEW, {} MISSING, {} UNREADABLE ({} problems of {} paths)",
        summary.ok,
        summary.modified,
        summary.new,
        summary.missing,
        summary.unreadable,
        summary.problems(),
        summary.total(),
    )
}

fn preamble(report: &Report) -> String {
    let mut text = header(report);
    text.push('\n');
    text.push_str(&counts(report));
    text.push_str("\n\n");
    let problems: Vec<&Row> = report
        .rows
        .iter()
        .filter(|row| row.status.is_problem())
        .collect();
    if problems.is_empty() {
        text.push_str("All files match the manifest.");
    } else {
        text.push_str("Problems:");
        for row in problems {
            text.push_str(&format!("\n{:<10} {}", row.status.label(), row.path));
        }
    }
    text
}

fn notes(report: &Report) -> String {
    let mut lines: Vec<String> = Vec::new();
    match report.verify_mode {
        Mode::Full => lines
            .push("Full check compares size and SHA-256; modification time is ignored.".to_owned()),
        Mode::Fast => lines.push(
            "Fast check compares path, size and modification time; it is a heuristic, not proof."
                .to_owned(),
        ),
    }
    if report.skipped_symlinks > 0 {
        lines.push(format!("Skipped symlinks: {}", report.skipped_symlinks));
    }
    if report.skipped_special > 0 {
        lines.push(format!("Skipped special files: {}", report.skipped_special));
    }
    lines.push(UNCHANGED_NOTE.to_owned());

    let mut text = String::from("Notes:");
    for line in lines {
        text.push_str("\n- ");
        text.push_str(&line);
    }
    text
}

fn entry_detail(entry: &FileEntry) -> String {
    format!(
        "size: {} bytes ({}); modified: {}; sha256: {}",
        entry.size,
        format_bytes(entry.size),
        format_utc(entry.mtime_ns),
        entry.sha256.as_deref().unwrap_or("none"),
    )
}
