//! Tests for folder verification (#plan-4).

use std::fs::{self, File, FileTimes};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use seqfolder_diff::core::hash::HashOutcome;
use seqfolder_diff::core::manifest::{Manifest, create_manifest};
use seqfolder_diff::core::types::{CoreError, FileEntry, Mode, Progress};
use seqfolder_diff::core::verify::{Report, Row, Status, Summary, classify_hashed, verify_folder};
use tempfile::TempDir;

const DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn record(root: &Path, mode: Mode) -> Manifest {
    create_manifest(root, mode, &[], &no_cancel(), &mut |_| {}).unwrap()
}

fn check(root: &Path, manifest: &Manifest, mode: Mode) -> Report {
    let cancel = no_cancel();
    verify_folder(
        root,
        manifest,
        Path::new("m.json"),
        mode,
        &[],
        &cancel,
        &mut |_| {},
    )
    .unwrap()
}

fn row<'a>(report: &'a Report, path: &str) -> &'a Row {
    report
        .rows
        .iter()
        .find(|row| row.path == path)
        .unwrap_or_else(|| panic!("no row for {path}"))
}

fn fact(path: &str, size: u64, mtime_ns: i64, sha256: Option<&str>) -> FileEntry {
    FileEntry {
        path: path.to_owned(),
        size,
        mtime_ns,
        sha256: sha256.map(str::to_owned),
    }
}

fn set_mtime(path: &Path, seconds_after_epoch: u64) {
    // Windows needs a write handle to change file times; a read-only `File::open` fails with
    // PermissionDenied there (it happens to work on macOS).
    let file = File::options().write(true).open(path).unwrap();
    let stamp = UNIX_EPOCH + Duration::from_secs(seconds_after_epoch);
    file.set_times(FileTimes::new().set_modified(stamp))
        .unwrap();
}

fn restore_mtime(path: &Path, mtime_ns: i64) {
    let file = File::options().write(true).open(path).unwrap();
    let nanos = u64::try_from(mtime_ns).unwrap();
    let stamp = UNIX_EPOCH + Duration::from_nanos(nanos);
    file.set_times(FileTimes::new().set_modified(stamp))
        .unwrap();
}

// --- status helpers ----------------------------------------------------------------------------

#[test]
fn status_labels_problems_and_sort_rank_are_stable() {
    assert_eq!(Status::Ok.label(), "OK");
    assert_eq!(Status::Modified.label(), "MODIFIED");
    assert_eq!(Status::New.label(), "NEW");
    assert_eq!(Status::Missing.label(), "MISSING");
    assert_eq!(Status::Unreadable.label(), "UNREADABLE");

    assert!(!Status::Ok.is_problem());
    for status in [
        Status::Modified,
        Status::New,
        Status::Missing,
        Status::Unreadable,
    ] {
        assert!(status.is_problem());
    }
    assert_eq!(Status::Modified.sort_rank(), 0);
    assert_eq!(Status::New.sort_rank(), 1);
    assert_eq!(Status::Missing.sort_rank(), 2);
    assert_eq!(Status::Unreadable.sort_rank(), 3);
    assert_eq!(Status::Ok.sort_rank(), 4);
}

#[test]
fn summary_counts_rows_and_reports_totals() {
    let rows = vec![
        Row {
            path: "a".into(),
            status: Status::Ok,
            recorded: None,
            current: None,
            note: None,
        },
        Row {
            path: "b".into(),
            status: Status::Modified,
            recorded: None,
            current: None,
            note: None,
        },
        Row {
            path: "c".into(),
            status: Status::New,
            recorded: None,
            current: None,
            note: None,
        },
        Row {
            path: "d".into(),
            status: Status::Missing,
            recorded: None,
            current: None,
            note: None,
        },
        Row {
            path: "e".into(),
            status: Status::Unreadable,
            recorded: None,
            current: None,
            note: None,
        },
        Row {
            path: "f".into(),
            status: Status::Modified,
            recorded: None,
            current: None,
            note: None,
        },
    ];
    let summary = Summary::from_rows(&rows);
    assert_eq!(summary.ok, 1);
    assert_eq!(summary.modified, 2);
    assert_eq!(summary.new, 1);
    assert_eq!(summary.missing, 1);
    assert_eq!(summary.unreadable, 1);
    assert_eq!(summary.total(), 6);
    assert_eq!(summary.problems(), 5);
    assert_eq!(Summary::from_rows(&[]), Summary::default());
}

// --- central scenario --------------------------------------------------------------------------

#[test]
fn unchanged_folder_is_all_ok_in_both_modes() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("a.txt"), b"alpha");
    write_file(&dir.path().join("sub/b.bin"), b"beta");

    for mode in [Mode::Fast, Mode::Full] {
        let manifest = record(dir.path(), mode);
        let report = check(dir.path(), &manifest, mode);
        assert_eq!(report.rows.len(), 2, "mode {mode:?}");
        assert!(report.rows.iter().all(|row| row.status == Status::Ok));
        assert_eq!(report.summary.ok, 2);
        assert_eq!(report.summary.problems(), 0);
        assert_eq!(report.verify_mode, mode);
        assert_eq!(report.manifest_mode, mode);
        assert_eq!(report.hashes_checked, mode == Mode::Full);
        assert_eq!(report.manifest_created_at, manifest.created_at);
        assert!(report.generated_at.ends_with(" UTC"));
        for row in &report.rows {
            assert!(row.recorded.is_some());
            assert!(row.current.is_some());
            assert!(row.note.is_none());
        }
    }
}

#[test]
fn change_add_remove_produce_exactly_modified_new_missing() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("a.txt"), b"alpha");
    write_file(&dir.path().join("b.txt"), b"bravo");
    write_file(&dir.path().join("c.txt"), b"charlie");
    let manifest = record(dir.path(), Mode::Full);

    write_file(
        &dir.path().join("a.txt"),
        b"alpha changed to a longer string",
    );
    write_file(&dir.path().join("d.txt"), b"delta");
    fs::remove_file(dir.path().join("c.txt")).unwrap();

    let report = check(dir.path(), &manifest, Mode::Full);
    let statuses: Vec<(&str, Status)> = report
        .rows
        .iter()
        .map(|row| (row.path.as_str(), row.status))
        .collect();
    assert_eq!(
        statuses,
        vec![
            ("a.txt", Status::Modified),
            ("b.txt", Status::Ok),
            ("c.txt", Status::Missing),
            ("d.txt", Status::New),
        ]
    );
    assert_eq!(report.summary.ok, 1);
    assert_eq!(report.summary.modified, 1);
    assert_eq!(report.summary.new, 1);
    assert_eq!(report.summary.missing, 1);
    assert_eq!(report.summary.unreadable, 0);

    // Size-different MODIFIED is decided without hashing; NEW is never hashed.
    assert_eq!(row(&report, "a.txt").current.as_ref().unwrap().sha256, None);
    assert_eq!(row(&report, "d.txt").current.as_ref().unwrap().sha256, None);
    assert_eq!(row(&report, "d.txt").recorded, None);
    assert!(row(&report, "c.txt").current.is_none());
    assert!(row(&report, "c.txt").recorded.is_some());
    // The untouched file was hashed, so its current digest is known.
    assert_eq!(
        row(&report, "b.txt")
            .current
            .as_ref()
            .unwrap()
            .sha256
            .as_deref(),
        row(&report, "b.txt")
            .recorded
            .as_ref()
            .unwrap()
            .sha256
            .as_deref()
    );
}

// --- mode semantics ----------------------------------------------------------------------------

#[test]
fn full_check_ignores_mtime_when_bytes_match() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.txt");
    write_file(&path, b"same bytes");
    let manifest = record(dir.path(), Mode::Full);

    write_file(&path, b"same bytes");
    set_mtime(&path, 1_600_000_000);

    let report = check(dir.path(), &manifest, Mode::Full);
    assert_eq!(row(&report, "a.txt").status, Status::Ok);
    assert_eq!(
        row(&report, "a.txt").current.as_ref().unwrap().mtime_ns,
        1_600_000_000_000_000_000
    );
}

#[test]
fn fast_check_flags_mtime_change() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.txt");
    write_file(&path, b"same bytes");
    let manifest = record(dir.path(), Mode::Fast);

    write_file(&path, b"same bytes");
    set_mtime(&path, 1_600_000_000);

    let report = check(dir.path(), &manifest, Mode::Fast);
    assert_eq!(row(&report, "a.txt").status, Status::Modified);
    assert!(!report.hashes_checked);
}

#[test]
fn full_manifest_verified_in_fast_mode_has_hashes_checked_false() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("a.txt"), b"alpha");
    let manifest = record(dir.path(), Mode::Full);

    let report = check(dir.path(), &manifest, Mode::Fast);
    assert_eq!(report.manifest_mode, Mode::Full);
    assert_eq!(report.verify_mode, Mode::Fast);
    assert!(!report.hashes_checked);
    assert!(report.rows.iter().all(|row| row.status == Status::Ok));
    // A fast run never opens a file to hash it.
    assert!(
        report
            .rows
            .iter()
            .all(|row| row.current.as_ref().unwrap().sha256.is_none())
    );
}

#[test]
fn fast_manifest_cannot_be_verified_in_full_mode() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("a.txt"), b"alpha");
    let manifest = record(dir.path(), Mode::Fast);

    let cancel = no_cancel();
    let result = verify_folder(
        dir.path(),
        &manifest,
        Path::new("m.json"),
        Mode::Full,
        &[],
        &cancel,
        &mut |_| {},
    );
    assert_eq!(result.unwrap_err(), CoreError::NoHashes);
}

#[test]
fn same_size_content_change_is_modified_in_full() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("a.txt");
    write_file(&path, b"AAAA");
    let manifest = record(dir.path(), Mode::Full);
    let original_mtime = manifest.entries[0].mtime_ns;

    write_file(&path, b"BBBB");
    // Keep the snapshot stable so a real digest comparison (not `Changed`) decides the row.
    restore_mtime(&path, original_mtime);

    let report = check(dir.path(), &manifest, Mode::Full);
    let result = row(&report, "a.txt");
    assert_eq!(result.status, Status::Modified);
    assert_eq!(result.note, None);
    let current_digest = result.current.as_ref().unwrap().sha256.as_deref().unwrap();
    assert_ne!(
        current_digest,
        result.recorded.as_ref().unwrap().sha256.as_deref().unwrap()
    );
    assert_eq!(current_digest.len(), 64);
}

#[cfg(unix)]
#[test]
fn unreadable_file_becomes_unreadable_in_full_mode() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("secret.txt");
    write_file(&path, b"secret");
    let manifest = record(dir.path(), Mode::Full);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let report = check(dir.path(), &manifest, Mode::Full);
    // Restore before asserting so cleanup and later inspection see a normal file.
    let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));

    let result = row(&report, "secret.txt");
    assert_eq!(result.status, Status::Unreadable);
    assert!(result.note.as_deref().is_some_and(|note| !note.is_empty()));
    assert!(
        result
            .current
            .as_ref()
            .is_some_and(|file| file.sha256.is_none())
    );
    assert_eq!(report.summary.unreadable, 1);
}

// --- hashing facts and outcome mapping ---------------------------------------------------------

#[test]
fn new_files_are_not_hashed_and_current_digest_is_only_set_when_computed() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("old.txt"), b"old");
    let manifest = record(dir.path(), Mode::Full);
    write_file(&dir.path().join("fresh.txt"), b"fresh contents");

    let report = check(dir.path(), &manifest, Mode::Full);
    let new = row(&report, "fresh.txt");
    assert_eq!(new.status, Status::New);
    assert!(new.recorded.is_none());
    assert_eq!(new.current.as_ref().unwrap().sha256, None);
    assert!(
        row(&report, "old.txt")
            .current
            .as_ref()
            .unwrap()
            .sha256
            .is_some()
    );
}

#[test]
fn classify_hashed_covers_every_hash_outcome() {
    let upper = DIGEST.to_uppercase();

    let (status, current, note) =
        classify_hashed(Some(&upper), &HashOutcome::Hashed(DIGEST.into()));
    assert_eq!(status, Status::Ok);
    assert_eq!(current.as_deref(), Some(DIGEST));
    assert_eq!(note, None);

    let other = "f".repeat(64);
    let (status, current, note) =
        classify_hashed(Some(DIGEST), &HashOutcome::Hashed(other.clone()));
    assert_eq!(status, Status::Modified);
    assert_eq!(current.as_deref(), Some(other.as_str()));
    assert_eq!(note, None);

    let (status, current, note) = classify_hashed(None, &HashOutcome::Hashed(DIGEST.into()));
    assert_eq!(status, Status::Modified);
    assert_eq!(current.as_deref(), Some(DIGEST));
    assert_eq!(note, None);

    let (status, current, note) = classify_hashed(Some(DIGEST), &HashOutcome::Changed);
    assert_eq!(status, Status::Modified);
    assert_eq!(current, None);
    assert_eq!(
        note.as_deref(),
        Some("File changed while it was being hashed.")
    );

    let (status, current, note) =
        classify_hashed(Some(DIGEST), &HashOutcome::Failed("cannot open x".into()));
    assert_eq!(status, Status::Unreadable);
    assert_eq!(current, None);
    assert_eq!(note.as_deref(), Some("cannot open x"));
}

// --- scan facts and report structure -----------------------------------------------------------

#[test]
fn empty_folder_produces_no_rows() {
    let dir = TempDir::new().unwrap();
    let manifest = record(dir.path(), Mode::Full);
    let report = check(dir.path(), &manifest, Mode::Full);
    assert!(report.rows.is_empty());
    assert_eq!(report.summary, Summary::default());
    assert_eq!(report.skipped_symlinks, 0);
}

#[cfg(unix)]
#[test]
fn skipped_symlinks_are_propagated_from_scan() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("real.txt"), b"x");
    fs::create_dir_all(dir.path().join("sub")).unwrap();
    symlink(dir.path().join("real.txt"), dir.path().join("link.txt")).unwrap();
    symlink(dir.path().join("sub"), dir.path().join("linkdir")).unwrap();

    let manifest = record(dir.path(), Mode::Full);
    let report = check(dir.path(), &manifest, Mode::Full);
    assert_eq!(report.skipped_symlinks, 2);
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].path, "real.txt");
}

#[test]
fn rows_are_sorted_by_path() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("z.txt"), b"z");
    write_file(&dir.path().join("a.txt"), b"a");
    write_file(&dir.path().join("sub/m.txt"), b"m");
    let manifest = record(dir.path(), Mode::Full);

    let report = check(dir.path(), &manifest, Mode::Full);
    let paths: Vec<&str> = report.rows.iter().map(|row| row.path.as_str()).collect();
    assert_eq!(paths, ["a.txt", "sub/m.txt", "z.txt"]);
}

#[test]
fn exclude_list_is_respected_during_verification() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("keep.txt"), b"keep");
    write_file(&dir.path().join("skip.txt"), b"old");
    let cancel = no_cancel();
    let manifest = create_manifest(
        dir.path(),
        Mode::Full,
        &["skip.txt".to_owned()],
        &cancel,
        &mut |_| {},
    )
    .unwrap();

    // A newly created excluded file must not appear as NEW.
    write_file(&dir.path().join("skip.txt"), b"changed");
    let cancel = no_cancel();
    let report = verify_folder(
        dir.path(),
        &manifest,
        Path::new("m.json"),
        Mode::Full,
        &["skip.txt".to_owned()],
        &cancel,
        &mut |_| {},
    )
    .unwrap();

    assert_eq!(report.rows.len(), 1);
    assert_eq!(row(&report, "keep.txt").status, Status::Ok);
}

#[test]
fn progress_announces_hashing_in_full_only() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("a.txt"), b"a");
    write_file(&dir.path().join("b.txt"), b"bb");
    let manifest = record(dir.path(), Mode::Full);
    let cancel = no_cancel();

    let mut full_progress = Vec::new();
    verify_folder(
        dir.path(),
        &manifest,
        Path::new("m.json"),
        Mode::Full,
        &[],
        &cancel,
        &mut |progress| full_progress.push(progress),
    )
    .unwrap();
    assert!(
        full_progress
            .iter()
            .any(|p| matches!(p, Progress::Scanning { .. }))
    );
    let first_hash = full_progress
        .iter()
        .find(|p| matches!(p, Progress::Hashing { .. }))
        .expect("full mode must report hashing");
    match first_hash {
        Progress::Hashing {
            bytes_done,
            files_done,
            total_files,
            ..
        } => {
            assert_eq!(*bytes_done, 0);
            assert_eq!(*files_done, 0);
            assert_eq!(*total_files, 2);
        }
        Progress::Scanning { .. } => unreachable!(),
    }

    let mut fast_progress = Vec::new();
    verify_folder(
        dir.path(),
        &manifest,
        Path::new("m.json"),
        Mode::Fast,
        &[],
        &cancel,
        &mut |progress| fast_progress.push(progress),
    )
    .unwrap();
    assert!(
        fast_progress
            .iter()
            .all(|p| matches!(p, Progress::Scanning { .. }))
    );
}

#[test]
fn pre_set_cancel_is_propagated() {
    let dir = TempDir::new().unwrap();
    let manifest = Manifest::new(Mode::Fast, vec![fact("a.txt", 1, 1, None)]);
    let cancel = AtomicBool::new(true);
    let result = verify_folder(
        dir.path(),
        &manifest,
        Path::new("m.json"),
        Mode::Fast,
        &[],
        &cancel,
        &mut |_| {},
    );
    assert_eq!(result.unwrap_err(), CoreError::Cancelled);
}
