//! Tests for the manifest layer (#plan-3).
//!
//! Full-mode create tests depend on `hash.rs`, which is a stub owned by the hash-engine teammate
//! until integration. They are expected to fail with a `todo!` panic in this worktree.

use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use seqfolder_diff::core::hash::sha256_reader;
use seqfolder_diff::core::manifest::{
    FORMAT, Manifest, create_manifest, default_manifest_name, default_report_name, exclusion_for,
    load_manifest, save_manifest, write_atomic,
};
use seqfolder_diff::core::types::{CoreError, FileEntry, Mode, Progress};
use serde_json::{Value, json};
use tempfile::TempDir;

fn entry(path: &str, size: u64, mtime_ns: i64, sha256: Option<&str>) -> FileEntry {
    FileEntry {
        path: path.to_owned(),
        size,
        mtime_ns,
        sha256: sha256.map(str::to_owned),
    }
}

fn write_file(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn valid_fast_json() -> Value {
    json!({
        "format": FORMAT,
        "schema_version": 1,
        "created_at": "2026-12-16T11:14:05Z",
        "mode": "fast",
        "entries": [{"path": "a.txt", "size": 3, "mtime_ns": 1}]
    })
}

fn valid_full_json() -> Value {
    json!({
        "format": FORMAT,
        "schema_version": 1,
        "created_at": "2026-12-16T11:14:05Z",
        "mode": "full",
        "algorithm": "sha256",
        "entries": [{
            "path": "a.txt",
            "size": 3,
            "mtime_ns": 1,
            "sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        }]
    })
}

fn from_value(value: Value) -> Result<Manifest, CoreError> {
    Manifest::from_json(&value.to_string())
}

fn manifest_error<T: std::fmt::Debug>(result: Result<T, CoreError>) -> String {
    match result {
        Err(CoreError::Manifest(message)) => message,
        other => panic!("expected a Manifest error, got {other:?}"),
    }
}

// --- new / validate / total_bytes -------------------------------------------------------------

#[test]
fn new_sets_format_version_time_and_mode() {
    let fast = Manifest::new(Mode::Fast, vec![]);
    assert_eq!(fast.format, FORMAT);
    assert_eq!(fast.schema_version, 1);
    assert!(fast.created_at.ends_with('Z'));
    assert!(!fast.created_at.is_empty());
    assert_eq!(fast.mode, Mode::Fast);
    assert_eq!(fast.algorithm, None);

    let full = Manifest::new(Mode::Full, vec![]);
    assert_eq!(full.mode, Mode::Full);
    assert_eq!(full.algorithm.as_deref(), Some("sha256"));
}

#[test]
fn total_bytes_sums_entry_sizes() {
    let manifest = Manifest::new(
        Mode::Fast,
        vec![
            entry("a", 10, 0, None),
            entry("b", 32, 0, None),
            entry("c", 0, 0, None),
        ],
    );
    assert_eq!(manifest.total_bytes(), 42);
}

#[test]
fn validate_accepts_valid_fast_and_full() {
    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert!(
        Manifest::new(Mode::Fast, vec![entry("a.txt", 1, 1, None)])
            .validate()
            .is_ok()
    );
    assert!(
        Manifest::new(Mode::Full, vec![entry("a.txt", 1, 1, Some(hash))])
            .validate()
            .is_ok()
    );
    assert!(Manifest::new(Mode::Fast, vec![]).validate().is_ok());
}

#[test]
fn validate_rejects_wrong_format_and_version() {
    let mut bad = Manifest::new(Mode::Fast, vec![]);
    bad.format = "something-else".to_owned();
    assert!(manifest_error(bad.validate()).contains("format"));

    let mut bad = Manifest::new(Mode::Fast, vec![]);
    bad.schema_version = 2;
    assert!(manifest_error(bad.validate()).contains('2'));
}

#[test]
fn validate_rejects_empty_created_at() {
    let mut bad = Manifest::new(Mode::Fast, vec![]);
    bad.created_at.clear();
    assert!(!manifest_error(bad.validate()).is_empty());
}

#[test]
fn validate_rejects_fast_with_algorithm_or_hash() {
    let mut bad = Manifest::new(Mode::Fast, vec![]);
    bad.algorithm = Some("sha256".to_owned());
    assert!(!manifest_error(bad.validate()).is_empty());

    let bad = Manifest::new(Mode::Fast, vec![entry("a.txt", 1, 1, Some("abc"))]);
    assert!(!manifest_error(bad.validate()).is_empty());
}

#[test]
fn validate_rejects_full_without_algorithm_or_hash() {
    let mut bad = Manifest::new(Mode::Full, vec![]);
    bad.algorithm = None;
    assert!(!manifest_error(bad.validate()).is_empty());

    let bad = Manifest::new(Mode::Full, vec![entry("a.txt", 1, 1, None)]);
    assert!(!manifest_error(bad.validate()).is_empty());
}

#[test]
fn validate_rejects_full_with_wrong_algorithm() {
    let mut bad = Manifest::new(Mode::Full, vec![]);
    bad.algorithm = Some("md5".to_owned());
    assert!(manifest_error(bad.validate()).contains("sha256"));
}

#[test]
fn validate_rejects_bad_but_accepts_uppercase_sha256() {
    let hash = "E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
    assert!(
        Manifest::new(Mode::Full, vec![entry("a.txt", 1, 1, Some(hash))])
            .validate()
            .is_ok()
    );
    for bad in ["", "abc", &"0".repeat(63), &"z".repeat(64)] {
        let m = Manifest::new(Mode::Full, vec![entry("a.txt", 1, 1, Some(bad))]);
        assert!(
            !manifest_error(m.validate()).is_empty(),
            "expected error for {bad}"
        );
    }
}

#[test]
fn validate_rejects_duplicate_paths() {
    let m = Manifest::new(
        Mode::Fast,
        vec![entry("a.txt", 1, 1, None), entry("a.txt", 2, 2, None)],
    );
    assert!(manifest_error(m.validate()).contains("a.txt"));
}

#[test]
fn validate_rejects_unsafe_paths() {
    for bad in ["/abs.txt", "a/../b", "a\\b", "", "a//b", "C:/x", "./a"] {
        let m = Manifest::new(Mode::Fast, vec![entry(bad, 1, 1, None)]);
        assert!(
            !manifest_error(m.validate()).is_empty(),
            "expected error for {bad:?}"
        );
    }
}

// --- JSON ------------------------------------------------------------------------------------

#[test]
fn to_json_is_pretty_with_newline_and_omits_fast_hash_fields() {
    let json = Manifest::new(Mode::Fast, vec![entry("a.txt", 3, 1, None)]).to_json();
    assert!(json.ends_with('\n'));
    assert!(json.contains("\n  \"format\""));
    assert!(!json.contains("\"algorithm\""));
    assert!(!json.contains("\"sha256\""));

    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    let json = Manifest::new(Mode::Full, vec![entry("a.txt", 3, 1, Some(hash))]).to_json();
    assert!(json.contains("\"algorithm\": \"sha256\""));
    assert!(json.contains(hash));
}

#[test]
fn json_round_trip_full_and_fast() {
    let hash = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    for manifest in [
        Manifest::new(Mode::Fast, vec![entry("a.txt", 3, 1, None)]),
        Manifest::new(Mode::Full, vec![entry("a.txt", 3, 1, Some(hash))]),
    ] {
        let loaded = Manifest::from_json(&manifest.to_json()).unwrap();
        assert_eq!(loaded, manifest);
    }
}

#[test]
fn from_json_ignores_unknown_extra_fields() {
    let mut value = valid_fast_json();
    value["future_field"] = json!({"note": "written by a newer version"});
    assert!(from_value(value).is_ok());
}

#[test]
fn from_json_rejects_wrong_format() {
    let mut value = valid_fast_json();
    value["format"] = json!("not-a-manifest");
    assert!(manifest_error(from_value(value)).contains("format"));
}

#[test]
fn from_json_rejects_unknown_version_and_names_it() {
    let mut value = valid_fast_json();
    value["schema_version"] = json!(2);
    assert!(manifest_error(from_value(value)).contains('2'));

    let mut value = valid_fast_json();
    value["schema_version"] = json!("1");
    assert!(!manifest_error(from_value(value)).is_empty());
}

#[test]
fn from_json_rejects_wrong_types() {
    for (key, value) in [
        ("format", json!(5)),
        ("mode", json!(5)),
        ("entries", json!("not an array")),
        ("created_at", json!(null)),
    ] {
        let mut document = valid_fast_json();
        document[key] = value;
        assert!(
            !manifest_error(from_value(document)).is_empty(),
            "bad field {key}"
        );
    }
}

#[test]
fn from_json_rejects_fast_with_hash_and_full_without_hash() {
    let mut fast = valid_fast_json();
    fast["entries"][0]["sha256"] =
        json!("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert!(!manifest_error(from_value(fast)).is_empty());

    let mut full = valid_full_json();
    full.as_object_mut().unwrap().remove("algorithm");
    assert!(!manifest_error(from_value(full)).is_empty());

    let mut full = valid_full_json();
    full["entries"][0].as_object_mut().unwrap().remove("sha256");
    assert!(!manifest_error(from_value(full)).is_empty());
}

#[test]
fn from_json_rejects_bad_hex() {
    let mut value = valid_full_json();
    value["entries"][0]["sha256"] = json!("not-hex");
    assert!(!manifest_error(from_value(value)).is_empty());
}

#[test]
fn from_json_rejects_malformed_json() {
    assert!(!manifest_error(Manifest::from_json("{not json")).is_empty());
}

// --- create_manifest -------------------------------------------------------------------------

#[test]
fn create_fast_manifest_is_sorted_and_hashless() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("b.txt"), b"bb");
    write_file(&dir.path().join("a.txt"), b"a");
    write_file(&dir.path().join("sub/c.bin"), b"ccc");

    let cancel = no_cancel();
    let mut progress = Vec::new();
    let manifest = create_manifest(dir.path(), Mode::Fast, &[], &cancel, &mut |p| {
        progress.push(p)
    })
    .unwrap();

    assert_eq!(manifest.mode, Mode::Fast);
    assert_eq!(manifest.algorithm, None);
    assert_eq!(
        manifest
            .entries
            .iter()
            .map(|e| e.path.as_str())
            .collect::<Vec<_>>(),
        ["a.txt", "b.txt", "sub/c.bin"]
    );
    assert!(manifest.entries.iter().all(|e| e.sha256.is_none()));
    assert_eq!(manifest.entries[0].size, 1);
    assert!(manifest.entries[0].mtime_ns > 0);
    assert!(matches!(
        progress.last(),
        Some(Progress::Scanning { files_found: 3 })
    ));
    manifest.validate().unwrap();
}

#[test]
fn create_fast_manifest_excludes_manifest_path_and_empty_folder() {
    let dir = TempDir::new().unwrap();
    write_file(&dir.path().join("keep.txt"), b"keep");
    write_file(&dir.path().join("old.seqfolder.json"), b"{}");

    let cancel = no_cancel();
    let manifest = create_manifest(
        dir.path(),
        Mode::Fast,
        &["old.seqfolder.json".to_owned()],
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(manifest.entries.len(), 1);
    assert_eq!(manifest.entries[0].path, "keep.txt");

    let empty = TempDir::new().unwrap();
    let manifest =
        create_manifest(empty.path(), Mode::Fast, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert!(manifest.entries.is_empty());
    manifest.validate().unwrap();
}

#[test]
fn create_full_manifest_digest_matches_reader() {
    let dir = TempDir::new().unwrap();
    let bytes = b"hello seqfolder";
    let file = dir.path().join("a.bin");
    write_file(&file, bytes);

    let expected = {
        let mut reader = fs::File::open(&file).unwrap();
        sha256_reader(&mut reader, &no_cancel(), &mut |_| {}).unwrap()
    };

    let cancel = no_cancel();
    let mut progress = Vec::new();
    let manifest = create_manifest(dir.path(), Mode::Full, &[], &cancel, &mut |p| {
        progress.push(p)
    })
    .unwrap();

    assert_eq!(manifest.algorithm.as_deref(), Some("sha256"));
    assert_eq!(manifest.entries.len(), 1);
    assert_eq!(
        manifest.entries[0].sha256.as_deref(),
        Some(expected.as_str())
    );
    // Scanning progress comes first; the hashing stage announces itself before any bytes.
    assert!(matches!(
        progress
            .iter()
            .find(|p| matches!(p, Progress::Hashing { .. })),
        Some(Progress::Hashing {
            bytes_done: 0,
            files_done: 0,
            total_files: 1,
            ..
        })
    ));
    manifest.validate().unwrap();
}

#[test]
fn create_full_manifest_on_empty_folder_is_valid() {
    let dir = TempDir::new().unwrap();
    let manifest = create_manifest(dir.path(), Mode::Full, &[], &no_cancel(), &mut |_| {}).unwrap();
    assert!(manifest.entries.is_empty());
    assert_eq!(manifest.algorithm.as_deref(), Some("sha256"));
    manifest.validate().unwrap();
}

// --- save / atomic write / load ---------------------------------------------------------------

#[test]
fn save_manifest_writes_valid_json() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    let manifest = Manifest::new(Mode::Fast, vec![entry("a.txt", 3, 1, None)]);
    save_manifest(&path, &manifest, false).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), manifest.to_json());
    assert_eq!(load_manifest(&path).unwrap(), manifest);
}

#[test]
fn save_manifest_without_overwrite_keeps_existing_bytes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    fs::write(&path, b"ORIGINAL").unwrap();
    let manifest = Manifest::new(Mode::Fast, vec![]);

    match save_manifest(&path, &manifest, false) {
        Err(CoreError::AlreadyExists(p)) => assert_eq!(p, path),
        other => panic!("expected AlreadyExists, got {other:?}"),
    }
    assert_eq!(fs::read(&path).unwrap(), b"ORIGINAL");
}

#[test]
fn save_manifest_overwrite_replaces_and_leaves_no_temp_files() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    fs::write(&path, b"OLD").unwrap();
    let manifest = Manifest::new(Mode::Fast, vec![entry("new.txt", 5, 2, None)]);

    save_manifest(&path, &manifest, true).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), manifest.to_json());

    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");
}

#[test]
fn save_manifest_missing_parent_is_an_io_error() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing/m.json");
    match save_manifest(&path, &Manifest::new(Mode::Fast, vec![]), false) {
        Err(CoreError::Io { path: p, .. }) => assert_eq!(p, path),
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn save_manifest_invalid_manifest_is_rejected_before_writing() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    let mut invalid = Manifest::new(Mode::Fast, vec![]);
    invalid.algorithm = Some("sha256".to_owned());
    match save_manifest(&path, &invalid, false) {
        Err(CoreError::Manifest(_)) => {}
        other => panic!("expected Manifest error, got {other:?}"),
    }
    assert!(!path.exists());
}

#[test]
fn write_atomic_without_overwrite_guards_existing_file() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    fs::write(&path, b"KEEP").unwrap();
    assert!(matches!(
        write_atomic(&path, b"NEW", false),
        Err(CoreError::AlreadyExists(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"KEEP");
    write_atomic(&path, b"NEW", true).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"NEW");
}

#[cfg(unix)]
#[test]
fn write_atomic_does_not_replace_a_dangling_symlink_without_overwrite() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("m.json");
    let target = dir.path().join("missing-target");
    symlink(&target, &path).unwrap();

    assert!(matches!(
        write_atomic(&path, b"NEW", false),
        Err(CoreError::AlreadyExists(_))
    ));
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!target.exists());
}

#[test]
fn load_manifest_missing_file_error_mentions_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("nope.json");
    let message = match load_manifest(&path) {
        Err(CoreError::Manifest(message)) => message,
        other => panic!("expected Manifest error, got {other:?}"),
    };
    assert!(message.contains("nope.json"), "message was: {message}");
}

#[test]
fn load_manifest_invalid_json_error_mentions_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("bad.json");
    fs::write(&path, b"{ bad json").unwrap();
    let message = match load_manifest(&path) {
        Err(CoreError::Manifest(message)) => message,
        other => panic!("expected Manifest error, got {other:?}"),
    };
    assert!(message.contains("bad.json"), "message was: {message}");
}

// --- exclusions and default names ------------------------------------------------------------

#[test]
fn exclusion_for_inside_outside_and_equal() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("sub")).unwrap();
    let outside = dir.path().join("outside.json");
    write_file(&outside, b"x");

    assert_eq!(
        exclusion_for(&root, &root.join("a.json")),
        Some("a.json".to_owned())
    );
    assert_eq!(
        exclusion_for(&root, &root.join("sub/b.json")),
        Some("sub/b.json".to_owned())
    );
    assert_eq!(exclusion_for(&root, &outside), None);
    assert_eq!(exclusion_for(&root, &root), None);
}

#[cfg(unix)]
#[test]
fn exclusion_for_canonicalizes_symlinked_root() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    let real = dir.path().join("real");
    fs::create_dir_all(real.join("sub")).unwrap();
    let link = dir.path().join("link");
    symlink(&real, &link).unwrap();

    assert_eq!(
        exclusion_for(&link, &link.join("m.json")),
        Some("m.json".to_owned())
    );
    assert_eq!(
        exclusion_for(&link, &link.join("sub/m.json")),
        Some("sub/m.json".to_owned())
    );
}

#[test]
fn default_names_are_derived_from_root_name() {
    assert_eq!(
        default_manifest_name(Path::new("/data/my_folder")),
        "my_folder.seqfolder.json"
    );
    assert_eq!(
        default_report_name(Path::new("/data/my_folder")),
        "my_folder.seqfolder-report.txt"
    );
    assert_eq!(
        default_manifest_name(Path::new("/")),
        "folder.seqfolder.json"
    );
    assert_eq!(
        default_report_name(Path::new("/")),
        "folder.seqfolder-report.txt"
    );
}

#[test]
fn validate_rejects_unsorted_entries() {
    let m = Manifest::new(
        Mode::Fast,
        vec![entry("b.txt", 1, 1, None), entry("a.txt", 1, 1, None)],
    );
    let message = manifest_error(m.validate());
    assert!(message.contains("not sorted"), "{message}");
}

#[test]
fn validate_rejects_a_creation_time_that_is_not_rfc3339_utc() {
    let mut m = Manifest::new(Mode::Fast, vec![]);
    m.created_at = "not-a-timestamp".into();
    let message = manifest_error(m.validate());
    assert!(message.contains("RFC 3339"), "{message}");
}
