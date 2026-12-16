use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use seqfolder_diff::core::scan::scan_folder;
use seqfolder_diff::core::types::{CoreError, Progress};
use tempfile::TempDir;

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn scans_nested_folders_sorted_with_hidden_files() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("b.txt"), b"hello");
    write(&dir.path().join("a.txt"), b"");
    write(&dir.path().join(".hidden"), b"secret");
    write(&dir.path().join("sub/deep/c.bin"), &[1u8; 10]);
    write(&dir.path().join("sub/.nested"), b"x");

    let mut progress = Vec::new();
    let result = scan_folder(dir.path(), &[], &no_cancel(), &mut |p| progress.push(p)).unwrap();

    let paths: Vec<&str> = result.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [".hidden", "a.txt", "b.txt", "sub/.nested", "sub/deep/c.bin"]
    );
    assert_eq!(result.files[0].size, 6);
    assert_eq!(result.files[1].size, 0);
    assert_eq!(result.files[4].size, 10);
    assert!(result.files.iter().all(|f| f.mtime_ns > 0));
    assert_eq!(result.skipped_symlinks, 0);
    assert_eq!(result.skipped_special, 0);
    assert_eq!(
        progress.last(),
        Some(&Progress::Scanning { files_found: 5 })
    );
}

#[test]
fn exclude_skips_a_file_and_a_whole_directory() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("keep.txt"), b"keep");
    write(&dir.path().join("manifest.json"), b"{}");
    write(&dir.path().join("skipdir/x.txt"), b"x");
    write(&dir.path().join("skipdir/sub/y.txt"), b"y");

    let exclude = vec!["manifest.json".to_owned(), "skipdir".to_owned()];
    let result = scan_folder(dir.path(), &exclude, &no_cancel(), &mut |_| {}).unwrap();
    let paths: Vec<&str> = result.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["keep.txt"]);
}

#[test]
fn empty_folder_is_valid_and_reports_zero() {
    let dir = TempDir::new().unwrap();
    let mut progress = Vec::new();
    let result = scan_folder(dir.path(), &[], &no_cancel(), &mut |p| progress.push(p)).unwrap();
    assert!(result.files.is_empty());
    assert_eq!(result.skipped_symlinks, 0);
    assert_eq!(progress, [Progress::Scanning { files_found: 0 }]);
}

#[test]
fn missing_root_or_a_file_as_root_is_a_folder_error() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("nope");
    match scan_folder(&missing, &[], &no_cancel(), &mut |_| {}) {
        Err(CoreError::Folder { path, .. }) => assert_eq!(path, missing),
        other => panic!("expected Folder error, got {other:?}"),
    }

    let file = dir.path().join("file.txt");
    write(&file, b"x");
    match scan_folder(&file, &[], &no_cancel(), &mut |_| {}) {
        Err(CoreError::Folder { path, .. }) => assert_eq!(path, file),
        other => panic!("expected Folder error, got {other:?}"),
    }
}

#[test]
fn pre_set_cancel_returns_cancelled() {
    let dir = TempDir::new().unwrap();
    write(&dir.path().join("a.txt"), b"a");
    let cancel = AtomicBool::new(true);
    let result = scan_folder(dir.path(), &[], &cancel, &mut |_| {});
    assert_eq!(result, Err(CoreError::Cancelled));
}

#[test]
fn cancel_from_the_progress_callback_stops_the_walk() {
    let dir = TempDir::new().unwrap();
    for i in 0..3 {
        write(&dir.path().join(format!("f{i}.txt")), b"x");
    }
    let cancel = AtomicBool::new(false);
    let mut seen = 0usize;
    let result = scan_folder(dir.path(), &[], &cancel, &mut |p| {
        if matches!(p, Progress::Scanning { .. }) {
            seen += 1;
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(result, Err(CoreError::Cancelled));
    assert!(seen >= 1);
}

#[test]
fn reports_progress_at_least_every_256_files_and_at_the_end() {
    let dir = TempDir::new().unwrap();
    for i in 0..300 {
        write(&dir.path().join(format!("f{i:03}.txt")), b"x");
    }
    let mut found = Vec::new();
    let result = scan_folder(dir.path(), &[], &no_cancel(), &mut |p| {
        if let Progress::Scanning { files_found } = p {
            found.push(files_found);
        }
    })
    .unwrap();
    assert_eq!(result.files.len(), 300);
    assert_eq!(found.first(), Some(&1));
    assert!(found.contains(&256));
    assert_eq!(found.last(), Some(&300));
    assert!(found.windows(2).all(|w| w[0] < w[1]));
}

#[cfg(unix)]
#[test]
fn symlinks_are_counted_and_never_followed() {
    use std::os::unix::fs::symlink;

    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    write(&outside.path().join("outside.txt"), b"outside");
    write(&dir.path().join("real.txt"), b"real");
    symlink(outside.path(), dir.path().join("link-dir")).unwrap();
    symlink(dir.path().join("real.txt"), dir.path().join("link-file")).unwrap();
    symlink(dir.path().join("missing"), dir.path().join("broken")).unwrap();

    let result = scan_folder(dir.path(), &[], &no_cancel(), &mut |_| {}).unwrap();
    let paths: Vec<&str> = result.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["real.txt"]);
    assert_eq!(result.skipped_symlinks, 3);
}

#[cfg(windows)]
#[test]
fn symlinks_are_counted_and_never_followed() {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let dir = TempDir::new().unwrap();
    let outside = TempDir::new().unwrap();
    write(&outside.path().join("outside.txt"), b"outside");
    write(&dir.path().join("real.txt"), b"real");
    // Creating symlinks on Windows may need Developer Mode or elevation; skip when refused.
    if symlink_dir(outside.path(), dir.path().join("link-dir")).is_err()
        || symlink_file(dir.path().join("real.txt"), dir.path().join("link-file")).is_err()
    {
        eprintln!("skipping symlink scan assertions: symlink creation was refused");
        return;
    }
    let result = scan_folder(dir.path(), &[], &no_cancel(), &mut |_| {}).unwrap();
    let paths: Vec<&str> = result.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["real.txt"]);
    assert_eq!(result.skipped_symlinks, 2);
}

#[cfg(unix)]
#[test]
fn a_backslash_in_a_name_is_an_unsupported_path() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("bad\\name.txt"), b"x").unwrap();
    match scan_folder(dir.path(), &[], &no_cancel(), &mut |_| {}) {
        Err(CoreError::UnsupportedPath { path, .. }) => assert!(path.contains('\\')),
        other => panic!("expected UnsupportedPath, got {other:?}"),
    }
}
