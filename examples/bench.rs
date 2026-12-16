//! Development benchmark for the v0.1 hashing engine (`#plan-6`).
//!
//! This is not a product CLI. It generates synthetic files in a temporary directory (or reads a
//! directory given with `--dir`) and measures `sha256_reader` / `sha256_files` through the public
//! core API. Run it in release mode:
//!
//! ```sh
//! cargo run --release --example bench -- --files 8 --size-mb 64
//! ```

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Instant, UNIX_EPOCH};

use seqfolder_diff::core::hash::{
    HashOutcome, HashTarget, default_threads, sha256_files, sha256_reader,
};

/// Bytes written per `write_all` while generating a synthetic file. The whole file is never
/// held in memory.
const CHUNK: usize = 256 * 1024;
const MIB: f64 = 1024.0 * 1024.0;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

const USAGE: &str = "Usage: cargo run --release --example bench -- [OPTIONS]

Options:
  --files N      Number of synthetic files to generate (default: 8)
  --size-mb N    MiB per synthetic file (default: 64)
  --dir PATH     Hash regular files in PATH instead of generating synthetic files
  --threads A,B  Worker counts to measure; 0 = machine default (default: 1,2,4,8,0)
  --help, -h     Show this help

Both `--option N` and `--option=N` are accepted. Warm-cache numbers only: the harness does not
drop the OS page cache.";

struct Config {
    files: usize,
    size_mb: u64,
    dir: Option<PathBuf>,
    threads: Vec<usize>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("bench: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(config) = parse_args(&args)? else {
        println!("{USAGE}");
        return Ok(());
    };

    // A TempDir is kept alive for the whole measurement and removed on drop, including on error.
    let temp = if config.dir.is_none() {
        Some(tempfile::TempDir::new().map_err(|e| format!("create temporary directory: {e}"))?)
    } else {
        None
    };

    let (targets, source) = match (&config.dir, &temp) {
        (Some(dir), _) => (
            targets_from_dir(dir)?,
            format!("directory: {}", dir.display()),
        ),
        (None, Some(tmp)) => {
            println!(
                "Generating {} synthetic files x {} MiB in {} ...",
                config.files,
                config.size_mb,
                tmp.path().display()
            );
            (
                generate(tmp.path(), config.files, config.size_mb)?,
                format!(
                    "synthetic ({} files x {} MiB)",
                    config.files, config.size_mb
                ),
            )
        }
        (None, None) => unreachable!("a temp dir is created when --dir is absent"),
    };

    let total_bytes = targets
        .iter()
        .fold(0u64, |sum, t| sum.saturating_add(t.size));
    let total_mib = total_bytes as f64 / MIB;
    println!("SeqFolder Diff hashing benchmark");
    println!("Source: {source}");
    println!("Files: {}   Total: {total_mib:.2} MiB\n", targets.len());

    let mut all_ok = true;

    // Single stream: the first file, one core, no pool overhead. The timer includes File::open.
    println!("Single stream (sha256_reader, one file, one thread)");
    print_header();
    let first = &targets[0];
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let hashed = {
        let mut file =
            File::open(&first.path).map_err(|e| format!("open {}: {e}", first.path.display()))?;
        sha256_reader(&mut file, &cancel, &mut |_| {}).map_err(|e| e.to_string())
    };
    let wall = start.elapsed().as_secs_f64();
    match hashed {
        Ok(_) => print_row("1 (reader)", 1, first.size, wall),
        Err(message) => {
            eprintln!(
                "  single stream failed for {}: {message}",
                first.path.display()
            );
            all_ok = false;
        }
    }
    println!();

    // Pool: all files for each requested worker count.
    println!("Parallel pool (sha256_files, all files)");
    print_header();
    for &requested in &config.threads {
        let effective = if requested == 0 {
            default_threads(targets.len())
        } else {
            requested
        };
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        // Progress is intentionally ignored here: callback overhead is not part of the measurement.
        let result = sha256_files(&targets, effective, &cancel, &mut |_| {});
        let wall = start.elapsed().as_secs_f64();
        let label = if requested == 0 {
            format!("0 (default {effective})")
        } else {
            requested.to_string()
        };

        match result {
            Ok(outcomes) => {
                all_ok &= validate_outcomes(&targets, &outcomes, &label);
                print_row(&label, targets.len(), total_bytes, wall);
            }
            Err(message) => {
                eprintln!("  threads {label}: {message}");
                all_ok = false;
            }
        }
    }

    println!("\nThroughput = total bytes / wall time (includes I/O and pool overhead).");
    println!("Files are freshly written or recently read: expect warm page-cache numbers.");

    if all_ok {
        Ok(())
    } else {
        Err("one or more measurements did not hash successfully; see errors above".to_owned())
    }
}

fn parse_args(args: &[String]) -> Result<Option<Config>, String> {
    let mut config = Config {
        files: 8,
        size_mb: 64,
        dir: None,
        threads: vec![1, 2, 4, 8, 0],
    };
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--help" || arg == "-h" {
            return Ok(None);
        }
        let (name, inline_value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (arg.as_str(), None),
        };
        match name {
            "--files" | "--size-mb" | "--dir" | "--threads" => {
                let value = match inline_value {
                    Some(value) => value.to_owned(),
                    None => {
                        index += 1;
                        args.get(index)
                            .ok_or_else(|| format!("missing value for {name}"))?
                            .clone()
                    }
                };
                match name {
                    "--files" => config.files = positive_usize(name, &value)?,
                    "--size-mb" => {
                        config.size_mb = value
                            .parse::<u64>()
                            .ok()
                            .filter(|&n| n > 0)
                            .ok_or_else(|| invalid(name, &value, "a positive integer"))?;
                    }
                    "--dir" => config.dir = Some(PathBuf::from(&value)),
                    "--threads" => config.threads = parse_threads(&value)?,
                    _ => unreachable!("name is checked above"),
                }
                index += 1;
            }
            _ => return Err(format!("unknown argument '{arg}' (see --help)")),
        }
    }

    if config.dir.is_some() && (config.files != 8 || config.size_mb != 64) {
        println!("Note: --files and --size-mb are ignored when --dir is given.");
    }
    Ok(Some(config))
}

fn positive_usize(name: &str, value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| invalid(name, value, "a positive integer"))
}

fn parse_threads(value: &str) -> Result<Vec<usize>, String> {
    let threads = value
        .split(',')
        .map(|part| {
            part.parse::<usize>()
                .map_err(|_| invalid("--threads", value, "comma-separated non-negative integers"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if threads.is_empty() {
        return Err(invalid("--threads", value, "at least one worker count"));
    }
    Ok(threads)
}

fn invalid(name: &str, value: &str, expected: &str) -> String {
    format!("invalid {name} value '{value}': expected {expected}")
}

fn targets_from_dir(dir: &Path) -> Result<Vec<HashTarget>, String> {
    let mut paths = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(|e| format!("read directory {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("read entry in {}: {e}", dir.display()))?;
        if entry
            .file_type()
            .map_err(|e| format!("inspect {}: {e}", entry.path().display()))?
            .is_file()
        {
            paths.push(entry.path());
        }
    }
    paths.sort();
    if paths.is_empty() {
        return Err(format!("no regular files in {}", dir.display()));
    }
    paths.iter().map(|path| target_for(path)).collect()
}

fn generate(dir: &Path, files: usize, size_mb: u64) -> Result<Vec<HashTarget>, String> {
    let size = size_mb
        .checked_mul(1024 * 1024)
        .ok_or_else(|| "--size-mb is too large".to_owned())?;
    let mut targets = Vec::with_capacity(files);
    for index in 0..files {
        let path = dir.join(format!("bench_{index:05}.bin"));
        write_synthetic_file(&path, size, index as u8)?;
        targets.push(target_for(&path)?);
    }
    Ok(targets)
}

/// Write `size` deterministic bytes in small chunks; never build a buffer the size of the file.
fn write_synthetic_file(path: &Path, size: u64, seed: u8) -> Result<(), String> {
    let mut file = File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?;
    let mut chunk = vec![0u8; CHUNK];
    for (index, byte) in chunk.iter_mut().enumerate() {
        *byte = (index.wrapping_mul(31).wrapping_add(seed as usize) & 0xff) as u8;
    }
    let mut left = size;
    while left > 0 {
        let count = (left as usize).min(CHUNK);
        file.write_all(&chunk[..count])
            .map_err(|e| format!("write {}: {e}", path.display()))?;
        left -= count as u64;
    }
    file.flush()
        .map_err(|e| format!("flush {}: {e}", path.display()))
}

fn target_for(path: &Path) -> Result<HashTarget, String> {
    let metadata = fs::metadata(path).map_err(|e| format!("inspect {}: {e}", path.display()))?;
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0);
    Ok(HashTarget {
        path: path.to_path_buf(),
        size: metadata.len(),
        mtime_ns,
    })
}

fn validate_outcomes(targets: &[HashTarget], outcomes: &[HashOutcome], label: &str) -> bool {
    if targets.len() != outcomes.len() {
        eprintln!(
            "  threads {label}: expected {} outcomes, got {}",
            targets.len(),
            outcomes.len()
        );
        return false;
    }
    let mut ok = true;
    for (target, outcome) in targets.iter().zip(outcomes) {
        match outcome {
            HashOutcome::Hashed(_) => {}
            HashOutcome::Changed => {
                eprintln!(
                    "  threads {label}: changed while hashing: {}",
                    target.path.display()
                );
                ok = false;
            }
            HashOutcome::Failed(message) => {
                eprintln!(
                    "  threads {label}: failed {}: {message}",
                    target.path.display()
                );
                ok = false;
            }
        }
    }
    ok
}

fn print_header() {
    println!(
        "  {:<16} {:>5} {:>10} {:>10} {:>8}",
        "threads", "files", "MiB", "wall (s)", "GiB/s"
    );
    println!("  {}", "-".repeat(53));
}

fn print_row(threads: &str, files: usize, bytes: u64, wall: f64) {
    let mib = bytes as f64 / MIB;
    let gibs = bytes as f64 / GIB / wall.max(1e-9);
    println!("  {threads:<16} {files:>5} {mib:>10.2} {wall:>10.3} {gibs:>8.2}");
}
