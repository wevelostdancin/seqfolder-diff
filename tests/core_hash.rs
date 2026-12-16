use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use seqfolder_diff::core::hash::{
    BUFFER_SIZE, HashOutcome, HashProgress, HashReadError, HashTarget, default_threads,
    sha256_files, sha256_reader,
};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

fn digest_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    for chunk in bytes.chunks(333) {
        hasher.update(chunk);
    }
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn mtime_ns(path: &Path) -> i64 {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    match modified.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).unwrap(),
        Err(before) => -i64::try_from(before.duration().as_nanos()).unwrap(),
    }
}

fn target_for(path: &Path) -> HashTarget {
    HashTarget {
        path: path.to_path_buf(),
        size: fs::metadata(path).unwrap().len(),
        mtime_ns: mtime_ns(path),
    }
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn digests(outcomes: &[HashOutcome]) -> Vec<String> {
    outcomes
        .iter()
        .map(|outcome| match outcome {
            HashOutcome::Hashed(hex) => hex.clone(),
            other => panic!("expected Hashed, got {other:?}"),
        })
        .collect()
}

#[test]
fn nist_vectors_and_cumulative_byte_callbacks() {
    let vectors: &[(&[u8], &str)] = &[
        (
            b"",
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            b"abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ];
    for (input, expected) in vectors {
        let mut reader = *input;
        let mut seen = Vec::new();
        let hex = sha256_reader(&mut reader, &no_cancel(), &mut |total| seen.push(total)).unwrap();
        assert_eq!(hex, *expected);
        if input.is_empty() {
            assert!(seen.is_empty());
        } else {
            assert_eq!(seen.last().copied(), Some(input.len() as u64));
            assert!(seen.windows(2).all(|w| w[0] < w[1]));
        }
    }

    let million_a = vec![b'a'; 1_000_000];
    let mut reader = million_a.as_slice();
    let hex = sha256_reader(&mut reader, &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(
        hex,
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    assert_eq!(BUFFER_SIZE, 1024 * 1024);
}

struct CancelAfterFirstChunk<'a> {
    bytes: &'a [u8],
    position: usize,
    cancel: &'a AtomicBool,
}

impl Read for CancelAfterFirstChunk<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.position >= self.bytes.len() {
            return Ok(0);
        }
        let count = buf.len().min(16).min(self.bytes.len() - self.position);
        buf[..count].copy_from_slice(&self.bytes[self.position..self.position + count]);
        self.position += count;
        self.cancel.store(true, Ordering::SeqCst);
        Ok(count)
    }
}

#[test]
fn reader_cancel_after_first_chunk_returns_cancelled() {
    let cancel = AtomicBool::new(false);
    let mut reader = CancelAfterFirstChunk {
        bytes: b"abcdefghijklmnopqrstuvwxyz",
        position: 0,
        cancel: &cancel,
    };
    let mut seen = Vec::new();
    let result = sha256_reader(&mut reader, &cancel, &mut |total| seen.push(total));
    assert_eq!(result, Err(HashReadError::Cancelled));
    assert_eq!(seen, [16]);
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("disk exploded"))
    }
}

#[test]
fn reader_io_error_returns_io_variant() {
    let mut reader = FailingReader;
    match sha256_reader(&mut reader, &no_cancel(), &mut |_| {}) {
        Err(HashReadError::Io(message)) => assert!(message.contains("disk exploded")),
        other => panic!("expected Io error, got {other:?}"),
    }
}

#[test]
fn default_threads_is_bounded_between_one_eight_and_file_count() {
    assert_eq!(default_threads(0), 1);
    assert_eq!(default_threads(1), 1);
    let parallelism = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    assert_eq!(default_threads(2), 2.min(parallelism));
    assert_eq!(default_threads(100), parallelism);
    assert!(parallelism >= 1);
}

#[test]
fn empty_targets_return_empty_results() {
    let mut calls = 0usize;
    let outcomes = sha256_files(&[], 4, &no_cancel(), &mut |_| calls += 1).unwrap();
    assert!(outcomes.is_empty());
}

#[test]
fn progress_is_monotonic_and_finishes_with_full_totals() {
    let dir = TempDir::new().unwrap();
    let mut targets = Vec::new();
    for (name, size) in [("a.bin", 3usize), ("b.bin", 5), ("c.bin", BUFFER_SIZE + 7)] {
        let path = dir.path().join(name);
        write(&path, &vec![name.as_bytes()[0]; size]);
        targets.push(target_for(&path));
    }
    let total_bytes: u64 = targets.iter().map(|t| t.size).sum();

    let mut seen = Vec::new();
    let outcomes = sha256_files(&targets, 4, &no_cancel(), &mut |p| seen.push(p)).unwrap();
    assert_eq!(digests(&outcomes).len(), 3);
    assert_eq!(
        seen.first(),
        Some(&HashProgress {
            bytes_done: 0,
            total_bytes,
            files_done: 0,
            total_files: 3,
        })
    );
    assert_eq!(
        seen.last(),
        Some(&HashProgress {
            bytes_done: total_bytes,
            total_bytes,
            files_done: 3,
            total_files: 3,
        })
    );
    assert!(seen.windows(2).all(|w| w[0].bytes_done <= w[1].bytes_done));
    assert!(seen.windows(2).all(|w| w[0].files_done <= w[1].files_done));
    assert!(
        seen.iter()
            .all(|p| p.total_bytes == total_bytes && p.total_files == 3)
    );
}

#[test]
fn parallel_results_equal_sequential_and_direct_reader() {
    let dir = TempDir::new().unwrap();
    let mut targets = Vec::new();
    for (name, size) in [
        ("empty.bin", 0usize),
        ("small.bin", 11),
        ("buffer.bin", BUFFER_SIZE),
        ("over.bin", BUFFER_SIZE + 123),
        ("long.bin", 3 * BUFFER_SIZE + 1),
    ] {
        let path = dir.path().join(name);
        let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        write(&path, &bytes);
        targets.push(target_for(&path));
    }

    let expected: Vec<String> = targets
        .iter()
        .map(|target| {
            let mut file = fs::File::open(&target.path).unwrap();
            let digest = sha256_reader(&mut file, &no_cancel(), &mut |_| {}).unwrap();
            assert_eq!(digest, digest_hex(&fs::read(&target.path).unwrap()));
            digest
        })
        .collect();

    let sequential: Vec<String> = targets
        .iter()
        .flat_map(|target| {
            let outcomes =
                sha256_files(std::slice::from_ref(target), 1, &no_cancel(), &mut |_| {}).unwrap();
            digests(&outcomes)
        })
        .collect();
    assert_eq!(sequential, expected);

    let parallel = sha256_files(&targets, 4, &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(digests(&parallel), expected);
}

#[test]
fn all_thread_counts_give_the_same_digests() {
    let dir = TempDir::new().unwrap();
    let mut targets = Vec::new();
    for i in 0..6 {
        let path = dir.path().join(format!("f{i}.bin"));
        let bytes: Vec<u8> = (0..(i + 1) * 4096).map(|j| (j * 7 + i) as u8).collect();
        write(&path, &bytes);
        targets.push(target_for(&path));
    }

    let one = digests(&sha256_files(&targets, 1, &no_cancel(), &mut |_| {}).unwrap());
    for threads in [2, 4, 8, 0] {
        let got = digests(&sha256_files(&targets, threads, &no_cancel(), &mut |_| {}).unwrap());
        assert_eq!(got, one, "thread count {threads} changed the digests");
    }
}

#[test]
fn wrong_snapshot_size_or_mtime_yields_changed() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("file.bin");
    write(&path, b"unchanged content");
    let good = target_for(&path);

    let bad_size = HashTarget {
        size: good.size + 1,
        ..good.clone()
    };
    let bad_mtime = HashTarget {
        mtime_ns: good.mtime_ns + 1_000_000_000,
        ..good.clone()
    };

    let outcomes =
        sha256_files(&[good, bad_size, bad_mtime], 3, &no_cancel(), &mut |_| {}).unwrap();
    assert!(matches!(&outcomes[0], HashOutcome::Hashed(_)));
    assert_eq!(outcomes[1], HashOutcome::Changed);
    assert_eq!(outcomes[2], HashOutcome::Changed);
}

#[test]
fn missing_file_yields_failed_without_panic() {
    let dir = TempDir::new().unwrap();
    let missing = HashTarget {
        path: dir.path().join("does-not-exist.bin"),
        size: 10,
        mtime_ns: 42,
    };
    let outcomes = sha256_files(&[missing], 1, &no_cancel(), &mut |_| {}).unwrap();
    match &outcomes[0] {
        HashOutcome::Failed(message) => assert!(!message.is_empty()),
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[test]
fn pre_set_cancel_returns_cancelled() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("file.bin");
    write(&path, b"x");
    let targets = [target_for(&path)];
    let cancel = AtomicBool::new(true);
    let result = sha256_files(&targets, 2, &cancel, &mut |_| {});
    assert_eq!(result, Err(HashReadError::Cancelled));
}

#[test]
fn cancel_from_first_progress_callback_returns_cancelled() {
    let dir = TempDir::new().unwrap();
    let mut targets = Vec::new();
    for i in 0..4 {
        let path = dir.path().join(format!("f{i}.bin"));
        write(&path, &vec![i as u8; BUFFER_SIZE]);
        targets.push(target_for(&path));
    }
    let cancel = AtomicBool::new(false);
    let mut calls = 0usize;
    let result = sha256_files(&targets, 2, &cancel, &mut |_| {
        calls += 1;
        cancel.store(true, Ordering::SeqCst);
    });
    assert_eq!(result, Err(HashReadError::Cancelled));
    assert!(calls >= 1);
}

#[test]
fn zero_byte_file_hashes_to_the_empty_digest() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("empty.bin");
    write(&path, b"");
    let outcomes = sha256_files(&[target_for(&path)], 1, &no_cancel(), &mut |_| {}).unwrap();
    assert_eq!(
        outcomes,
        vec![HashOutcome::Hashed(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned()
        )]
    );
}

#[test]
fn eight_mib_file_hashes_correctly_across_buffer_boundaries() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("large.bin");
    let size = 8 * 1024 * 1024 + 13;
    let mut bytes = Vec::with_capacity(size);
    let mut state = 0x1234_5678_u32;
    for _ in 0..size {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        bytes.push((state >> 24) as u8);
    }
    write(&path, &bytes);
    let expected = digest_hex(&bytes);

    let mut seen = Vec::new();
    let outcomes = sha256_files(&[target_for(&path)], 1, &no_cancel(), &mut |p| {
        seen.push(p.bytes_done)
    })
    .unwrap();
    assert_eq!(digests(&outcomes), vec![expected]);
    assert_eq!(seen.last().copied(), Some(size as u64));
}
