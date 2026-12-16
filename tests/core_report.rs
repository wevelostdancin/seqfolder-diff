//! Tests for human-readable reports (#plan-4).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use seqfolder_diff::core::manifest::create_manifest;
use seqfolder_diff::core::report::{format_bytes, full_report, save_report, summary_text};
use seqfolder_diff::core::types::{CoreError, FileEntry, Mode};
use seqfolder_diff::core::verify::{Report, Row, Status, Summary, verify_folder};
use tempfile::TempDir;

const DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const OTHER: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
const FULL_LINE: &str = "Hashes checked: yes — SHA-256 (full check).";
const FAST_LINE: &str = "Hashes were NOT checked — fast check compares size and modification time only (heuristic, not proof).";

fn fact(path: &str, size: u64, mtime_ns: i64, sha256: Option<&str>) -> FileEntry {
    FileEntry {
        path: path.to_owned(),
        size,
        mtime_ns,
        sha256: sha256.map(str::to_owned),
    }
}

fn synthetic(rows: Vec<Row>, manifest_mode: Mode, verify_mode: Mode) -> Report {
    Report {
        root: PathBuf::from("data/run"),
        manifest_path: PathBuf::from("data/run/m.json"),
        manifest_created_at: "2026-12-16T11:14:05Z".to_owned(),
        manifest_mode,
        verify_mode,
        generated_at: "2026-12-16 11:20:00 UTC".to_owned(),
        summary: Summary::from_rows(&rows),
        rows,
        skipped_symlinks: 0,
        skipped_special: 0,
        hashes_checked: verify_mode == Mode::Full,
    }
}

fn mixed_rows() -> Vec<Row> {
    vec![
        Row {
            path: "ok.txt".into(),
            status: Status::Ok,
            recorded: Some(fact("ok.txt", 3, 1, Some(DIGEST))),
            current: Some(fact("ok.txt", 3, 1, Some(DIGEST))),
            note: None,
        },
        Row {
            path: "modified.txt".into(),
            status: Status::Modified,
            recorded: Some(fact(
                "modified.txt",
                1024,
                1_797_419_645_000_000_000,
                Some(DIGEST),
            )),
            current: Some(fact(
                "modified.txt",
                2048,
                1_797_419_646_000_000_000,
                Some(OTHER),
            )),
            note: None,
        },
        Row {
            path: "new.txt".into(),
            status: Status::New,
            recorded: None,
            current: Some(fact("new.txt", 1536, 1_797_419_645_000_000_000, None)),
            note: None,
        },
        Row {
            path: "missing.txt".into(),
            status: Status::Missing,
            recorded: Some(fact(
                "missing.txt",
                512,
                1_797_419_645_000_000_000,
                Some(DIGEST),
            )),
            current: None,
            note: None,
        },
        Row {
            path: "unreadable.txt".into(),
            status: Status::Unreadable,
            recorded: Some(fact("unreadable.txt", 7, 1, Some(DIGEST))),
            current: Some(fact("unreadable.txt", 7, 1, None)),
            note: Some("cannot open unreadable.txt: Permission denied".into()),
        },
    ]
}

// --- format_bytes ------------------------------------------------------------------------------

#[test]
fn format_bytes_uses_iec_units_and_stated_precision() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(1), "1 B");
    assert_eq!(format_bytes(99), "99 B");
    assert_eq!(format_bytes(100), "100 B");
    assert_eq!(format_bytes(999), "999 B");
    assert_eq!(format_bytes(1023), "1023 B");
    assert_eq!(format_bytes(1024), "1.0 KiB");
    assert_eq!(format_bytes(1536), "1.5 KiB");
    assert_eq!(format_bytes(100 * 1024), "100 KiB");
    assert_eq!(format_bytes(1024 * 1024), "1.0 MiB");
    assert_eq!(format_bytes(1024_u64.pow(3)), "1.0 GiB");
    assert_eq!(format_bytes(1024_u64.pow(4)), "1.0 TiB");
    assert_eq!(format_bytes(1024_u64.pow(5)), "1024 TiB");
}

// --- summary_text: wording contract ------------------------------------------------------------

#[test]
fn full_summary_has_exact_wording_and_no_ok_list() {
    let row = Row {
        path: "only_ok.txt".into(),
        status: Status::Ok,
        recorded: Some(fact("only_ok.txt", 3, 1, Some(DIGEST))),
        current: Some(fact("only_ok.txt", 3, 1, Some(DIGEST))),
        note: None,
    };
    let text = summary_text(&synthetic(vec![row], Mode::Full, Mode::Full));

    assert!(text.contains(FULL_LINE), "text was:\n{text}");
    assert!(text.to_lowercase().contains("hashes checked"));
    assert!(text.contains("SHA-256"));
    assert!(text.contains("m.json"));
    assert!(text.contains("data/run"));
    assert!(text.contains("full"));
    assert!(text.contains("2026-12-16T11:14:05Z"));
    assert!(text.contains("2026-12-16 11:20:00 UTC"));
    assert!(text.contains("All files match the manifest."));
    assert!(
        !text.contains("only_ok.txt"),
        "summary must not list OK rows"
    );
}

#[test]
fn fast_summary_has_exact_wording_even_for_a_full_manifest() {
    let text = summary_text(&synthetic(mixed_rows(), Mode::Full, Mode::Fast));

    assert!(text.contains(FAST_LINE), "text was:\n{text}");
    assert!(text.to_lowercase().contains("not checked"));
    assert!(text.to_lowercase().contains("heuristic"));
    assert!(!text.to_lowercase().contains("hashes checked"));
    assert!(
        text.contains("The manifest contains SHA-256 values, but they were not compared."),
        "text was:\n{text}"
    );
    assert!(text.contains("m.json"));
    assert!(text.contains("data/run"));
    assert!(text.contains("fast"));
}

#[test]
fn fast_summary_for_fast_manifest_has_no_hash_note() {
    let text = summary_text(&synthetic(mixed_rows(), Mode::Fast, Mode::Fast));
    assert!(text.contains(FAST_LINE));
    assert!(!text.to_lowercase().contains("hashes checked"));
    assert!(!text.contains("The manifest contains SHA-256 values"));
}

#[test]
fn summary_lists_every_problem_with_its_status_word() {
    let statuses = [
        Status::Modified,
        Status::New,
        Status::Missing,
        Status::Unreadable,
        Status::Ok,
    ];
    let rows: Vec<Row> = (0..25usize)
        .map(|index| Row {
            path: format!("problem/{index:03}.txt"),
            status: statuses[index % 5],
            recorded: None,
            current: None,
            note: None,
        })
        .collect();
    let report = synthetic(rows, Mode::Full, Mode::Full);
    let text = summary_text(&report);

    for index in 0..25 {
        let path = format!("problem/{index:03}.txt");
        if index % 5 == 4 {
            assert!(!text.contains(&path), "OK row {path} must not be listed");
        } else {
            assert!(text.contains(&path), "missing problem {path}");
        }
    }
    let listed: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("problem/"))
        .collect();
    assert_eq!(listed.len(), 20, "problem list was truncated:\n{text}");
    for status in [
        Status::Modified,
        Status::New,
        Status::Missing,
        Status::Unreadable,
    ] {
        assert!(
            text.contains(status.label()),
            "missing status {}",
            status.label()
        );
    }
    assert_eq!(report.summary.problems(), 20);
}

#[test]
fn summary_includes_counts_exactly() {
    let text = summary_text(&synthetic(mixed_rows(), Mode::Full, Mode::Full));
    assert!(text.contains("1 OK"), "text was:\n{text}");
    assert!(text.contains("1 MODIFIED"));
    assert!(text.contains("1 NEW"));
    assert!(text.contains("1 MISSING"));
    assert!(text.contains("1 UNREADABLE"));
}

// --- full_report --------------------------------------------------------------------------------

#[test]
fn full_report_contains_every_row_with_details_and_notes() {
    let report = synthetic(mixed_rows(), Mode::Full, Mode::Full);
    let text = full_report(&report);

    for path in [
        "ok.txt",
        "modified.txt",
        "new.txt",
        "missing.txt",
        "unreadable.txt",
    ] {
        assert!(text.contains(path), "missing row {path}");
    }
    assert!(text.contains(FULL_LINE));
    assert!(text.contains("recorded"), "missing recorded details");
    assert!(text.contains("current"), "missing current details");
    assert!(text.contains("2048 bytes"), "missing exact size");
    assert!(text.contains("2.0 KiB"), "missing IEC size");
    assert!(text.contains("1.5 KiB"), "missing IEC size for a NEW file");
    assert!(
        text.contains("2026-12-16 11:14:05 UTC"),
        "missing modified UTC time"
    );
    assert!(
        text.contains(DIGEST) && text.contains(OTHER),
        "missing digests"
    );
    assert!(
        text.contains("cannot open unreadable.txt: Permission denied"),
        "missing note"
    );
    // Full mode: size + SHA-256, mtime ignored; source data untouched.
    assert!(text.contains("modification time is ignored"));
    assert!(text.to_lowercase().contains("not modified"));
    assert!(text.contains("read only"));
}

#[test]
fn full_report_fast_mode_never_claims_hashes_were_checked() {
    let report = synthetic(mixed_rows(), Mode::Fast, Mode::Fast);
    let text = full_report(&report);

    assert!(text.contains(FAST_LINE));
    assert!(text.to_lowercase().contains("not checked"));
    assert!(text.to_lowercase().contains("heuristic"));
    assert!(!text.to_lowercase().contains("hashes checked"));
    assert!(text.contains("cannot open unreadable.txt: Permission denied"));
    for path in [
        "ok.txt",
        "modified.txt",
        "new.txt",
        "missing.txt",
        "unreadable.txt",
    ] {
        assert!(text.contains(path));
    }
}

#[test]
fn full_report_states_skipped_symlink_count_when_nonzero() {
    let mut report = synthetic(vec![], Mode::Full, Mode::Full);
    report.skipped_symlinks = 3;
    let text = full_report(&report);
    assert!(text.contains("Skipped symlinks: 3"), "text was:\n{text}");

    let no_links = full_report(&synthetic(vec![], Mode::Full, Mode::Full));
    assert!(!no_links.contains("Skipped symlinks:"));
}

#[test]
fn report_from_real_verification_shows_manifest_path_and_both_timestamps() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.txt"), b"alpha").unwrap();
    let manifest = create_manifest(
        dir.path(),
        Mode::Full,
        &[],
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let elsewhere = TempDir::new().unwrap();
    let manifest_path = elsewhere.path().join("m.json");

    let report = verify_folder(
        dir.path(),
        &manifest,
        &manifest_path,
        Mode::Full,
        &[],
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    for text in [summary_text(&report), full_report(&report)] {
        assert!(text.contains(&manifest_path.display().to_string()));
        assert!(text.contains(&manifest.created_at));
        assert!(text.contains(&report.generated_at));
    }
}

// --- save_report --------------------------------------------------------------------------------

#[test]
fn save_report_writes_overwrite_guard_and_leaves_no_temp_files() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("report.txt");

    save_report(&path, "ORIGINAL", false).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "ORIGINAL");

    match save_report(&path, "REPLACEMENT", false) {
        Err(CoreError::AlreadyExists(ref existing)) => assert_eq!(existing, &path),
        other => panic!("expected AlreadyExists, got {other:?}"),
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), "ORIGINAL");

    save_report(&path, "REPLACEMENT", true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "REPLACEMENT");

    let leftovers: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
}

#[test]
fn save_report_with_missing_parent_is_an_io_error() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing/report.txt");
    match save_report(&path, "text", false) {
        Err(CoreError::Io { path: failed, .. }) => assert_eq!(failed, path),
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn report_never_claims_hashes_checked_when_the_flag_is_false() {
    let mut report = synthetic(mixed_rows(), Mode::Full, Mode::Full);
    report.hashes_checked = false;
    for text in [summary_text(&report), full_report(&report)] {
        assert!(
            !text.contains("Hashes checked: yes"),
            "a report with hashes_checked=false must not claim hashes were checked:\n{text}"
        );
        assert!(text.contains(FAST_LINE), "{text}");
        assert!(
            text.contains("The manifest contains SHA-256 values"),
            "{text}"
        );
    }
}
