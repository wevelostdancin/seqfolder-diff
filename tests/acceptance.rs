//! Black-box acceptance tests for SeqFolder Diff v0.1 (#plan-6, part 1).
//!
//! These tests are written from `docs/product-brief.md` and the v0.1 design/plan. They only
//! use the public core API and throwaway `tempfile::TempDir` folders: no committed fixtures,
//! no UI, no private helpers. When the core functions are still `todo!()` stubs these tests
//! panic at runtime; that is expected. The suite must always *compile*.

use std::collections::BTreeMap;
use std::fs::{self, File, FileTimes};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use seqfolder_diff::core::manifest::{
    Manifest, create_manifest, exclusion_for, load_manifest, save_manifest,
};
use seqfolder_diff::core::report::{full_report, save_report, summary_text};
use seqfolder_diff::core::types::{CoreError, Mode, Progress};
use seqfolder_diff::core::verify::{Status, verify_folder};
use tempfile::TempDir;

/// SHA-256 of "abc", used as a valid digest in hostile-manifest JSON so that only the path is
/// under test.
const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn status_map(report: &seqfolder_diff::core::verify::Report) -> BTreeMap<String, Status> {
    report
        .rows
        .iter()
        .map(|row| (row.path.clone(), row.status))
        .collect()
}

fn all_ok(report: &seqfolder_diff::core::verify::Report) -> bool {
    report.rows.iter().all(|row| row.status == Status::Ok)
}

fn fs_mtime_ns(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).unwrap(),
        Err(before) => -i64::try_from(before.duration().as_nanos()).unwrap(),
    }
}

/// Recursive path → (size, mtime_ns, content bytes) snapshot of a folder, using only std::fs.
fn snapshot_tree(root: &Path) -> BTreeMap<String, (u64, i64, Vec<u8>)> {
    fn walk(dir: &Path, prefix: &str, out: &mut BTreeMap<String, (u64, i64, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let file_type = entry.file_type().unwrap();
            if file_type.is_dir() {
                walk(&entry.path(), &relative, out);
            } else if file_type.is_file() {
                let metadata = entry.metadata().unwrap();
                out.insert(
                    relative,
                    (
                        metadata.len(),
                        fs_mtime_ns(&entry.path()),
                        fs::read(entry.path()).unwrap(),
                    ),
                );
            }
        }
    }

    let mut out = BTreeMap::new();
    walk(root, "", &mut out);
    out
}

fn manifest_json_with_path(path: &str) -> String {
    serde_json::json!({
        "format": "seqfolder-diff-manifest",
        "schema_version": 1,
        "created_at": "2026-12-16T11:14:05Z",
        "mode": "full",
        "algorithm": "sha256",
        "entries": [{
            "path": path,
            "size": 3,
            "mtime_ns": 0i64,
            "sha256": ABC_SHA256,
        }],
    })
    .to_string()
}

/// The design/plan promise: a report whose `hashes_checked == false` must not claim hashes were
/// checked, and must label the fast check as a heuristic.
fn assert_report_says_hashes_not_checked(text: &str) {
    let lower = text.to_lowercase();
    assert!(
        lower.contains("not checked"),
        "expected 'hashes were not checked' wording, got:\n{text}"
    );
    assert!(
        lower.contains("heuristic"),
        "fast mode must be labelled a heuristic, got:\n{text}"
    );
    assert!(
        !lower.contains("hashes checked"),
        "fast report must not claim hashes were checked, got:\n{text}"
    );
}

fn assert_report_says_hashes_checked(text: &str) {
    let lower = text.to_lowercase();
    assert!(
        lower.contains("hashes checked"),
        "full report must state hashes were checked, got:\n{text}"
    );
    assert!(
        lower.contains("sha-256") || lower.contains("sha256"),
        "full report must name SHA-256, got:\n{text}"
    );
}

// ---------------------------------------------------------------------------
// 1. Central product-brief scenario.
// ---------------------------------------------------------------------------

#[test]
fn central_scenario_records_then_reports_modified_new_missing_and_ok() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("keep_a.txt"), b"alpha");
    write_file(&root.join("keep_b.txt"), b"beta");
    write_file(&root.join("change.txt"), b"AAAAAAA");
    write_file(&root.join("remove.txt"), b"gone");
    write_file(&root.join("sub/nested.txt"), b"nested");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(manifest.entries.len(), 5, "every regular file is recorded");
    let manifest_path = tmp.path().join("manifest.json");

    // An unchanged folder is all OK in both modes.
    for mode in [Mode::Full, Mode::Fast] {
        let report = verify_folder(
            &root,
            &manifest,
            &manifest_path,
            mode,
            &[],
            &no_cancel(),
            &mut |_| {},
        )
        .unwrap();
        assert!(
            all_ok(&report),
            "unchanged folder must be all OK in {mode:?}: {report:?}"
        );
        assert_eq!(report.summary.total(), 5);
        assert_eq!(report.summary.problems(), 0);
    }

    // Change one file (same size, so full mode must use the hash), add one, remove one.
    write_file(&root.join("change.txt"), b"BBBBBBB");
    write_file(&root.join("added.txt"), b"fresh");
    fs::remove_file(root.join("remove.txt")).unwrap();

    for mode in [Mode::Full, Mode::Fast] {
        let report = verify_folder(
            &root,
            &manifest,
            &manifest_path,
            mode,
            &[],
            &no_cancel(),
            &mut |_| {},
        )
        .unwrap();
        let statuses = status_map(&report);
        assert_eq!(
            statuses.get("change.txt"),
            Some(&Status::Modified),
            "{mode:?}"
        );
        assert_eq!(statuses.get("added.txt"), Some(&Status::New), "{mode:?}");
        assert_eq!(
            statuses.get("remove.txt"),
            Some(&Status::Missing),
            "{mode:?}"
        );
        assert_eq!(statuses.get("keep_a.txt"), Some(&Status::Ok), "{mode:?}");
        assert_eq!(statuses.get("keep_b.txt"), Some(&Status::Ok), "{mode:?}");
        assert_eq!(
            statuses.get("sub/nested.txt"),
            Some(&Status::Ok),
            "{mode:?}"
        );
        assert_eq!(
            statuses.len(),
            6,
            "one manifest path became MISSING, one NEW file added"
        );

        assert_eq!(report.summary.modified, 1, "{mode:?}");
        assert_eq!(report.summary.new, 1, "{mode:?}");
        assert_eq!(report.summary.missing, 1, "{mode:?}");
        assert_eq!(report.summary.ok, 3, "{mode:?}");
        assert_eq!(report.summary.problems(), 3, "{mode:?}");
    }
}

// ---------------------------------------------------------------------------
// 2. Full-mode SHA-256 agrees with the system tool (Unix) / a known vector.
// ---------------------------------------------------------------------------

#[cfg(unix)]
fn sha256_via_command(path: &Path) -> Option<String> {
    let shown = path.to_string_lossy();
    let attempts: [(&str, Vec<&str>); 2] = [
        ("sha256sum", vec![shown.as_ref()]),
        ("shasum", vec!["-a", "256", shown.as_ref()]),
    ];
    for (tool, args) in attempts {
        if let Ok(output) = std::process::Command::new(tool).args(args).output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(token) = text.split_whitespace().next()
                && token.len() == 64
                && token.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Some(token.to_ascii_lowercase());
            }
        }
    }
    None
}

#[cfg(unix)]
#[test]
fn full_manifest_sha256_matches_system_sha256sum() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    let file = root.join("sample.bin");
    let content = b"seqfolder-diff acceptance: SHA-256 cross-check\n";
    write_file(&file, content);

    let Some(expected) = sha256_via_command(&file) else {
        eprintln!("skipping system SHA-256 cross-check: neither sha256sum nor shasum available");
        return;
    };

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    let entry = manifest
        .entries
        .iter()
        .find(|entry| entry.path == "sample.bin")
        .expect("sample.bin must be in the manifest");
    let actual = entry
        .sha256
        .as_deref()
        .expect("a full manifest must carry a SHA-256 digest");
    assert_eq!(actual.to_ascii_lowercase(), expected);
}

#[cfg(windows)]
#[test]
fn full_manifest_sha256_matches_known_vector() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("abc.txt"), b"abc");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    let entry = manifest
        .entries
        .iter()
        .find(|entry| entry.path == "abc.txt")
        .expect("abc.txt must be in the manifest");
    assert_eq!(
        entry.sha256.as_deref().unwrap().to_ascii_lowercase(),
        ABC_SHA256
    );
}

// ---------------------------------------------------------------------------
// 3. Same-size content change with the original mtime restored.
// ---------------------------------------------------------------------------

#[test]
fn full_verify_catches_same_size_change_with_restored_mtime() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    let file = root.join("same.bin");
    write_file(&file, b"AAAAAAAA");

    let original_mtime = fs::metadata(&file).unwrap().modified().unwrap();
    let original_ns = fs_mtime_ns(&file);
    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    let manifest_path = tmp.path().join("manifest.json");

    // Same byte count; put the original modification time back.
    write_file(&file, b"BBBBBBBB");
    let restore = FileTimes::new().set_modified(original_mtime);
    if File::options()
        .write(true)
        .open(&file)
        .and_then(|handle| handle.set_times(restore))
        .is_err()
    {
        eprintln!("skipping mtime restore: set_times is unsupported here");
        return;
    }
    if fs_mtime_ns(&file) != original_ns {
        eprintln!("skipping: filesystem did not restore the mtime exactly");
        return;
    }
    assert_eq!(fs::metadata(&file).unwrap().len(), 8);

    let full = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        status_map(&full).get("same.bin"),
        Some(&Status::Modified),
        "full verification must catch a same-size, same-mtime content change"
    );

    let fast = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Fast,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        status_map(&fast).get("same.bin"),
        Some(&Status::Ok),
        "documented fast-mode heuristic: equal size + mtime is reported OK"
    );
}

// ---------------------------------------------------------------------------
// 4. Mode honesty: no false claim that hashes were checked.
// ---------------------------------------------------------------------------

#[test]
fn unchanged_fast_manifest_verifies_ok_in_fast_mode_without_hash_claims() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"a");
    write_file(&root.join("b.txt"), b"bb");

    let manifest = create_manifest(&root, Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert!(
        manifest.entries.iter().all(|entry| entry.sha256.is_none()),
        "a fast manifest must carry no hashes"
    );
    let manifest_path = tmp.path().join("fast-manifest.json");
    save_manifest(&manifest_path, &manifest, false).unwrap();

    let report = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Fast,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(all_ok(&report));
    assert!(!report.hashes_checked);
    assert_eq!(report.verify_mode, Mode::Fast);
    assert_eq!(report.manifest_mode, Mode::Fast);

    for text in [summary_text(&report), full_report(&report)] {
        assert_report_says_hashes_not_checked(&text);
        assert!(
            text.to_lowercase().contains("fast"),
            "report must state the mode: {text}"
        );
        assert!(
            text.contains("fast-manifest.json"),
            "report must name the manifest: {text}"
        );
    }
}

#[test]
fn unchanged_full_manifest_is_ok_in_full_mode_and_heuristic_in_fast_mode() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"aaa");
    write_file(&root.join("b.txt"), b"bbb");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert!(
        manifest.entries.iter().all(|entry| entry.sha256.is_some()),
        "a full manifest must carry a hash for every entry"
    );
    let manifest_path = tmp.path().join("full-manifest.json");
    save_manifest(&manifest_path, &manifest, false).unwrap();

    let full = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(all_ok(&full));
    assert!(full.hashes_checked);
    assert_eq!(full.verify_mode, Mode::Full);
    for text in [summary_text(&full), full_report(&full)] {
        assert_report_says_hashes_checked(&text);
        assert!(
            text.to_lowercase().contains("full"),
            "report must state the mode: {text}"
        );
        assert!(
            text.contains("full-manifest.json"),
            "report must name the manifest"
        );
    }

    // A full manifest may be checked in fast mode, but then no hashes are checked.
    let fast = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Fast,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(all_ok(&fast));
    assert!(!fast.hashes_checked);
    for text in [summary_text(&fast), full_report(&fast)] {
        assert_report_says_hashes_not_checked(&text);
    }
}

#[test]
fn fast_manifest_cannot_be_full_verified() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"a");
    let manifest = create_manifest(&root, Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();

    match verify_folder(
        &root,
        &manifest,
        &tmp.path().join("m.json"),
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    ) {
        Err(CoreError::NoHashes) => {}
        other => panic!("expected NoHashes for fast manifest in full mode, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 5. Source data immutability.
// ---------------------------------------------------------------------------

#[test]
fn recording_and_verifying_never_change_source_data() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"contents of a");
    write_file(&root.join("sub/b.bin"), &[7u8; 33]);
    write_file(&root.join(".hidden"), b"hidden");
    write_file(&root.join("sub/deep/c.txt"), b"c");

    let before = snapshot_tree(&root);
    assert_eq!(before.len(), 4);

    let fast = create_manifest(&root, Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();
    let full = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    // Keep the manifests outside the source folder so they do not change its file set.
    let fast_path = tmp.path().join("fast.json");
    let full_path = tmp.path().join("full.json");
    save_manifest(&fast_path, &fast, false).unwrap();
    save_manifest(&full_path, &full, false).unwrap();

    let report_fast = verify_folder(
        &root,
        &fast,
        &fast_path,
        Mode::Fast,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    let report_full = verify_folder(
        &root,
        &full,
        &full_path,
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(all_ok(&report_fast));
    assert!(all_ok(&report_full));

    let after = snapshot_tree(&root);
    assert_eq!(
        after, before,
        "creating and verifying must not touch source files"
    );
    let expected_paths: BTreeMap<_, ()> = [
        ".hidden".to_owned(),
        "a.txt".to_owned(),
        "sub/b.bin".to_owned(),
        "sub/deep/c.txt".to_owned(),
    ]
    .into_iter()
    .map(|path| (path, ()))
    .collect();
    assert_eq!(
        after
            .keys()
            .cloned()
            .map(|key| (key, ()))
            .collect::<BTreeMap<_, ()>>(),
        expected_paths,
        "no unexpected files appeared in the source folder"
    );
}

// ---------------------------------------------------------------------------
// 6. Atomic, overwrite-guarded manifest saving.
// ---------------------------------------------------------------------------

#[test]
fn save_manifest_is_atomic_and_never_silently_overwrites() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"a");
    let fast = create_manifest(&root, Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();
    let full = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();

    let save_dir = tmp.path().join("saves");
    fs::create_dir_all(&save_dir).unwrap();
    let target = save_dir.join("snapshot.json");

    save_manifest(&target, &fast, false).unwrap();
    let first_bytes = fs::read(&target).unwrap();
    assert_eq!(first_bytes, fast.to_json().into_bytes());

    // Existing destination + overwrite=false: error, original bytes untouched.
    match save_manifest(&target, &full, false) {
        Err(CoreError::AlreadyExists(path)) => assert_eq!(path, target),
        other => panic!("expected AlreadyExists, got {other:?}"),
    }
    assert_eq!(fs::read(&target).unwrap(), first_bytes);

    // Explicit overwrite replaces the bytes.
    save_manifest(&target, &full, true).unwrap();
    assert_eq!(fs::read(&target).unwrap(), full.to_json().into_bytes());

    // No temp files left behind in the destination directory.
    let names: Vec<String> = fs::read_dir(&save_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&"snapshot.json".to_owned()), "{names:?}");
    assert!(
        names.iter().all(|name| !name.contains("tmp")),
        "temporary files must be cleaned up: {names:?}"
    );
}

// ---------------------------------------------------------------------------
// 7. Reports: mode, hashes claim, counts, every problem path, and saving.
// ---------------------------------------------------------------------------

#[test]
fn report_text_covers_mode_counts_and_every_problem_path_and_saves_guarded() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("stable.txt"), b"stable");
    write_file(&root.join("modified.txt"), b"AAAA");
    write_file(&root.join("removed.txt"), b"bye");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    let manifest_path = tmp.path().join("m.json");
    save_manifest(&manifest_path, &manifest, false).unwrap();

    write_file(&root.join("modified.txt"), b"BBBB");
    write_file(&root.join("added.txt"), b"new");
    fs::remove_file(root.join("removed.txt")).unwrap();

    let report = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.summary.modified, 1);
    assert_eq!(report.summary.new, 1);
    assert_eq!(report.summary.missing, 1);
    assert_eq!(report.summary.ok, 1);

    let summary = summary_text(&report);
    let detailed = full_report(&report);
    for text in [&summary, &detailed] {
        assert_report_says_hashes_checked(text);
        assert!(text.to_lowercase().contains("full"), "mode missing: {text}");
        assert!(text.contains("m.json"), "manifest path missing: {text}");
        for word in ["MODIFIED", "NEW", "MISSING"] {
            assert!(text.contains(word), "status {word} missing: {text}");
        }
        for path in ["modified.txt", "added.txt", "removed.txt"] {
            assert!(text.contains(path), "problem path {path} missing: {text}");
        }
        // Counts are part of the summary (one of each problem here).
        assert!(text.contains('1'), "counts missing: {text}");
    }

    let save_dir = tmp.path().join("reports");
    fs::create_dir_all(&save_dir).unwrap();
    let report_path = save_dir.join("report.txt");
    save_report(&report_path, &detailed, false).unwrap();
    assert_eq!(fs::read(&report_path).unwrap(), detailed.into_bytes());

    let original_report_bytes = fs::read(&report_path).unwrap();
    let changed = "different report content";
    match save_report(&report_path, changed, false) {
        Err(CoreError::AlreadyExists(path)) => assert_eq!(path, report_path),
        other => panic!("expected AlreadyExists from save_report, got {other:?}"),
    }
    assert_eq!(fs::read(&report_path).unwrap(), original_report_bytes);
    save_report(&report_path, changed, true).unwrap();
    assert_eq!(fs::read(&report_path).unwrap(), changed.as_bytes());

    let names: Vec<String> = fs::read_dir(&save_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.contains("tmp")),
        "report temp files must be cleaned up: {names:?}"
    );
}

// ---------------------------------------------------------------------------
// 8. Streaming progress and cancellation on a large file.
// ---------------------------------------------------------------------------

#[test]
fn large_file_hashing_reports_progress_and_completes() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    fs::create_dir_all(&root).unwrap();
    let big = root.join("big.bin");
    let chunk = vec![0x5a_u8; 64 * 1024];
    let mut handle = File::create(&big).unwrap();
    for _ in 0..512 {
        handle.write_all(&chunk).unwrap(); // 32 MiB, generated, not a fixture
    }
    drop(handle);

    let mut hashing = Vec::new();
    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |progress| {
        if let Progress::Hashing { .. } = progress {
            hashing.push(progress);
        }
    })
    .unwrap();

    assert!(
        !hashing.is_empty(),
        "full create must report hashing progress"
    );
    match hashing.last().unwrap() {
        Progress::Hashing {
            bytes_done,
            total_bytes,
            files_done,
            total_files,
        } => {
            assert_eq!(bytes_done, total_bytes, "final progress must reach 100%");
            assert_eq!(files_done, total_files);
            assert_eq!(*total_files, 1);
            assert!(*total_bytes >= 32 * 1024 * 1024);
        }
        _ => unreachable!(),
    }
    assert!(
        manifest.entries[0].sha256.is_some(),
        "the large file must be hashed"
    );
}

#[test]
fn pre_set_cancel_aborts_full_manifest_and_writes_nothing() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.bin"), &[1u8; 1024]);
    let cancel = AtomicBool::new(true);

    let result = create_manifest(&root, Mode::Full, &[], &cancel, &mut |_| {});
    assert_eq!(result, Err(CoreError::Cancelled));

    let json_files: Vec<PathBuf> = fs::read_dir(tmp.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    assert!(
        json_files.is_empty(),
        "cancelled run must write no manifest: {json_files:?}"
    );
}

#[test]
fn cancel_from_progress_callback_aborts_full_manifest() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    for name in ["a.bin", "b.bin", "c.bin"] {
        write_file(&root.join(name), &[3u8; 64 * 1024]);
    }
    let cancel = AtomicBool::new(false);
    let mut saw_hashing = false;

    let result = create_manifest(&root, Mode::Full, &[], &cancel, &mut |progress| {
        if matches!(progress, Progress::Hashing { .. }) {
            saw_hashing = true;
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(result, Err(CoreError::Cancelled));
    assert!(
        saw_hashing,
        "the cancel test must actually reach the hashing stage"
    );
}

// ---------------------------------------------------------------------------
// 9. Folder edges: empty, hidden, symlinks, manifest-in-root, unreadable, bad JSON.
// ---------------------------------------------------------------------------

#[test]
fn empty_folder_produces_an_empty_manifest_and_an_all_ok_report() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("empty");
    fs::create_dir_all(&root).unwrap();

    let fast = create_manifest(&root, Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();
    let full = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert!(fast.entries.is_empty());
    assert!(full.entries.is_empty());

    let manifest_path = tmp.path().join("m.json");
    for (manifest, mode) in [(&fast, Mode::Fast), (&full, Mode::Full)] {
        let report = verify_folder(
            &root,
            manifest,
            &manifest_path,
            mode,
            &[],
            &no_cancel(),
            &mut |_| {},
        )
        .unwrap();
        assert!(all_ok(&report));
        assert_eq!(report.summary.total(), 0);
        assert_eq!(report.rows.len(), 0);
    }
}

#[test]
fn hidden_files_are_recorded_and_verified() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join(".hidden"), b"secret");
    write_file(&root.join(".dir/.nested"), b"nested");
    write_file(&root.join("visible.txt"), b"visible");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    let paths: Vec<&str> = manifest
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert_eq!(paths, [".dir/.nested", ".hidden", "visible.txt"]);

    let report = verify_folder(
        &root,
        &manifest,
        &tmp.path().join("m.json"),
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(status_map(&report).get(".hidden"), Some(&Status::Ok));
    assert!(all_ok(&report));
}

#[cfg(unix)]
#[test]
fn symlinks_are_skipped_and_counted_in_manifest_and_report() {
    use std::os::unix::fs::symlink;

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    let outside = tmp.path().join("outside");
    write_file(&root.join("real.txt"), b"real");
    write_file(&outside.join("outside.txt"), b"outside");
    symlink(&outside, root.join("link-dir")).unwrap();
    symlink(root.join("real.txt"), root.join("link-file")).unwrap();

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(manifest.entries.len(), 1, "symlinks are never recorded");
    assert!(
        manifest
            .entries
            .iter()
            .all(|entry| entry.path != "link-file")
    );

    let report = verify_folder(
        &root,
        &manifest,
        &tmp.path().join("m.json"),
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(all_ok(&report));
    assert_eq!(report.skipped_symlinks, 2);
    assert!(
        status_map(&report)
            .keys()
            .all(|path| path != "link-dir" && path != "link-file")
    );
}

#[cfg(windows)]
#[test]
fn symlinks_are_skipped_and_counted_in_manifest_and_report() {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    let outside = tmp.path().join("outside");
    write_file(&root.join("real.txt"), b"real");
    write_file(&outside.join("outside.txt"), b"outside");
    if symlink_dir(&outside, root.join("link-dir")).is_err()
        || symlink_file(root.join("real.txt"), root.join("link-file")).is_err()
    {
        eprintln!("skipping symlink assertions: symlink creation was refused");
        return;
    }
    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(manifest.entries.len(), 1);
    let report = verify_folder(
        &root,
        &manifest,
        &tmp.path().join("m.json"),
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.skipped_symlinks, 2);
}

#[test]
fn manifest_inside_root_is_excluded_from_its_own_scan_and_verification() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("a.txt"), b"a");
    write_file(&root.join("sub/b.txt"), b"b");
    let manifest_path = root.join("data.seqfolder.json");

    let exclusion = exclusion_for(&root, &manifest_path)
        .expect("a manifest inside the root must yield an exclusion");
    assert_eq!(exclusion, "data.seqfolder.json");
    assert!(
        exclusion_for(&root, &tmp.path().join("outside.json")).is_none(),
        "a file outside the root must not be excluded"
    );

    let manifest = create_manifest(
        &root,
        Mode::Full,
        std::slice::from_ref(&exclusion),
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(
        manifest.entries.iter().all(|entry| entry.path != exclusion),
        "the manifest must not list itself"
    );
    save_manifest(&manifest_path, &manifest, false).unwrap();

    let report = verify_folder(
        &root,
        &manifest,
        &manifest_path,
        Mode::Full,
        std::slice::from_ref(&exclusion),
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();
    assert!(
        status_map(&report).keys().all(|path| path != &exclusion),
        "the manifest must not appear as NEW on verification"
    );
    assert!(all_ok(&report));
    assert_eq!(report.summary.total(), 2);
}

#[cfg(unix)]
#[test]
fn unreadable_file_is_unreadable_not_ok_in_full_verify() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("data");
    write_file(&root.join("ok.txt"), b"ok");
    let blocked = root.join("blocked.bin");
    write_file(&blocked, b"secret");

    let manifest = create_manifest(&root, Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
    let elevated = fs::read(&blocked).is_ok();

    let report = verify_folder(
        &root,
        &manifest,
        &tmp.path().join("m.json"),
        Mode::Full,
        &[],
        &no_cancel(),
        &mut |_| {},
    )
    .unwrap();

    // Restore so TempDir cleanup is tidy and the file is not left unreadable.
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o644)).unwrap();

    if elevated {
        eprintln!("skipping UNREADABLE assertion: process can read mode-000 files");
        return;
    }
    assert_eq!(
        status_map(&report).get("blocked.bin"),
        Some(&Status::Unreadable),
        "an unreadable file must never be OK"
    );
    assert_eq!(report.summary.unreadable, 1);
    assert_eq!(status_map(&report).get("ok.txt"), Some(&Status::Ok));
}

#[test]
fn invalid_manifest_json_is_rejected_with_a_clear_error() {
    let tmp = TempDir::new().unwrap();

    let broken = tmp.path().join("broken.json");
    fs::write(&broken, "{ this is not valid json").unwrap();
    match load_manifest(&broken) {
        Err(CoreError::Manifest(message)) => {
            assert!(!message.trim().is_empty(), "error must name the problem");
        }
        other => panic!("expected Manifest error for invalid JSON, got {other:?}"),
    }

    let unknown_version = serde_json::json!({
        "format": "seqfolder-diff-manifest",
        "schema_version": 99u32,
        "created_at": "2026-12-16T11:14:05Z",
        "mode": "full",
        "algorithm": "sha256",
        "entries": [],
    })
    .to_string();
    match Manifest::from_json(&unknown_version) {
        Err(CoreError::Manifest(message)) => {
            assert!(
                message.contains("99"),
                "error must name the bad version: {message}"
            );
        }
        other => panic!("expected Manifest error for unknown version, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// 10. Path safety: hostile manifest paths are rejected.
// ---------------------------------------------------------------------------

#[test]
fn unsafe_manifest_paths_are_rejected_by_from_json_and_load_manifest() {
    for bad in [
        "../escape",
        "/etc/passwd",
        "a\\b",
        "a/../b",
        "./a",
        "a//b",
        "C:/tmp/x",
    ] {
        let json = manifest_json_with_path(bad);
        match Manifest::from_json(&json) {
            Err(CoreError::Manifest(message)) => {
                assert!(
                    !message.is_empty(),
                    "unsafe path {bad:?} must be rejected with a reason"
                )
            }
            other => panic!("unsafe path {bad:?} was accepted: {other:?}"),
        }
    }

    let tmp = TempDir::new().unwrap();
    let file = tmp.path().join("unsafe.json");
    fs::write(&file, manifest_json_with_path("../escape")).unwrap();
    match load_manifest(&file) {
        Err(CoreError::Manifest(_)) => {}
        other => panic!("load_manifest accepted an unsafe path: {other:?}"),
    }
}
