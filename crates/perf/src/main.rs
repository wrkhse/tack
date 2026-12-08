//! `tack-perf`: measures the filesystem plugin and checks the numbers
//! against the snapshots committed in `crates/perf/snapshots/`.
//!
//! ```text
//! tack-perf check <gungraun.json>   compare; fail on a number out of tolerance
//! tack-perf bless <gungraun.json>   write the measured numbers as the snapshots
//! tack-perf wall                    wall-clock times with hyperfine (local only)
//! ```

mod measure;
mod snapshot;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use measure::Process;
use snapshot::{Snapshot, Tolerance};
use tack_perf::{Binaries, Scenario};

const SNAPSHOTS: [Snapshot; 4] = [
    Snapshot {
        file: "cpu.toml",
        header: "Instructions per run under Callgrind; within 1%.\nfront: filesystem --mcp, without the worker; worker: the call's worker, unsandboxed.",
        tolerance: |_| Tolerance::PerMille(10),
    },
    Snapshot {
        file: "heap.toml",
        header: "Heap allocations under DHAT: total bytes and blocks, and bytes live at the peak; exact.",
        tolerance: |_| Tolerance::Exact,
    },
    Snapshot {
        file: "memory.toml",
        header: "Peak RSS in KiB, the lowest of five runs; within 10%.\nfront: filesystem --mcp with tack-exec and the sandboxed worker; worker: the worker alone, unsandboxed.",
        tolerance: |_| Tolerance::PerMille(100),
    },
    Snapshot {
        file: "storage.toml",
        header: "Release binary sizes, within 2%; entries each call creates or changes and their bytes, exact.",
        tolerance: |key| {
            if key.ends_with("_written") {
                Tolerance::Exact
            } else {
                Tolerance::PerMille(20)
            }
        },
    },
];

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tack-perf: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[OsString]) -> io::Result<ExitCode> {
    let binaries = Binaries::release()?;
    let words: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
    match words.as_slice() {
        ["check", json] => check(&binaries, Path::new(json), false),
        ["bless", json] => check(&binaries, Path::new(json), true),
        ["rss", scenario, which] => {
            let scenario = parse_scenario(scenario)?;
            let process = match *which {
                "front" => Process::Front,
                "worker" => Process::Worker,
                other => return Err(usage(&format!("not front or worker: {other}"))),
            };
            println!("{}", measure::rss(&binaries, scenario, process)?);
            Ok(ExitCode::SUCCESS)
        }
        ["prepare"] => tack_perf::prepare(&binaries).map(|()| ExitCode::SUCCESS),
        ["wall"] => wall(&binaries),
        _ => Err(usage("tack-perf check|bless <gungraun.json> | wall")),
    }
}

fn usage(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

fn parse_scenario(name: &str) -> io::Result<Scenario> {
    Scenario::ALL
        .into_iter()
        .find(|scenario| scenario.name() == name)
        .ok_or_else(|| usage(&format!("no scenario {name}")))
}

/// Measures everything, writes it to `target/perf-snapshots/`, and compares
/// it with the committed snapshots, or replaces them when `bless`.
fn check(binaries: &Binaries, json: &Path, bless: bool) -> io::Result<ExitCode> {
    let (cpu, heap) = measure::valgrind(&fs::read_to_string(json)?)?;
    let measured = [
        cpu,
        heap,
        measure::memory(binaries)?,
        measure::storage(binaries)?,
    ];
    let committed_folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("snapshots");
    let measured_folder = measured_folder(binaries);

    for (snapshot, values) in SNAPSHOTS.iter().zip(&measured) {
        snapshot.write(&measured_folder, values)?;
    }
    println!("measured snapshots: {}", measured_folder.display());
    if bless {
        for (snapshot, values) in SNAPSHOTS.iter().zip(&measured) {
            snapshot.write(&committed_folder, values)?;
            println!("wrote {}", committed_folder.join(snapshot.file).display());
        }
        return Ok(ExitCode::SUCCESS);
    }

    let mut changes = Vec::new();
    for (snapshot, values) in SNAPSHOTS.iter().zip(&measured) {
        for change in snapshot.compare(&snapshot.read(&committed_folder)?, values) {
            println!("{}: {change}", snapshot.file);
            changes.push(change);
        }
    }
    if !snapshot::passes(&changes) {
        println!(
            "a number moved out of tolerance or a key changed: run tack-perf bless and commit crates/perf/snapshots/"
        );
        return Ok(ExitCode::FAILURE);
    }
    Ok(ExitCode::SUCCESS)
}

fn measured_folder(binaries: &Binaries) -> PathBuf {
    binaries
        .filesystem
        .parent()
        .and_then(Path::parent)
        .map_or_else(
            || PathBuf::from("perf-snapshots"),
            |target| target.join("perf-snapshots"),
        )
}

/// Cold start and each call's wall-clock time with hyperfine, from a freshly
/// prepared workspace each run. Timings on shared machines are noise, so CI
/// only builds this.
fn wall(binaries: &Binaries) -> io::Result<ExitCode> {
    let me = std::env::current_exe()?;
    let inputs = Path::new(tack_perf::ROOT).with_extension("inputs");
    fs::create_dir_all(&inputs)?;
    for scenario in Scenario::ALL {
        let input = inputs.join(format!("{}.jsonl", scenario.name()));
        fs::write(&input, scenario.mcp_input())?;
        let status = Command::new("hyperfine")
            .args(["--warmup", "3", "--runs", "10", "--shell", "none"])
            .arg("--command-name")
            .arg(scenario.name())
            .arg("--prepare")
            .arg(format!("{} prepare", me.display()))
            .arg("--input")
            .arg(&input)
            .arg(format!(
                "env HOME={} {} --mcp",
                tack_perf::home().display(),
                binaries.filesystem.display()
            ))
            .status()?;
        if !status.success() {
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenarios_are_named_as_in_the_snapshots() {
        for scenario in Scenario::ALL {
            assert_eq!(parse_scenario(scenario.name()).ok(), Some(scenario));
        }
        assert!(parse_scenario("nope").is_err_and(|error| error.to_string() == "no scenario nope"));
    }

    #[test]
    fn measured_snapshots_go_beside_the_profile_folder() {
        let binaries = Binaries {
            filesystem: PathBuf::from("/t/release/filesystem"),
            tack_exec: PathBuf::from("/t/release/tack-exec"),
        };
        assert_eq!(measured_folder(&binaries), Path::new("/t/perf-snapshots"));
        let bare = Binaries {
            filesystem: PathBuf::from("filesystem"),
            tack_exec: PathBuf::new(),
        };
        assert_eq!(measured_folder(&bare), Path::new("perf-snapshots"));
    }

    #[test]
    fn each_snapshot_has_its_tolerance() {
        let [cpu, heap, memory, storage] = &SNAPSHOTS;
        assert_eq!(
            (cpu.tolerance)("front.cold_start.instructions"),
            Tolerance::PerMille(10)
        );
        assert_eq!(
            (heap.tolerance)("front.cold_start.total_bytes"),
            Tolerance::Exact
        );
        assert_eq!(
            (memory.tolerance)("cold_start.front.peak_rss_kib"),
            Tolerance::PerMille(100)
        );
        assert_eq!(
            (storage.tolerance)("filesystem.bytes"),
            Tolerance::PerMille(20)
        );
        assert_eq!(
            (storage.tolerance)("write_file.files_written"),
            Tolerance::Exact
        );
        assert_eq!(
            (storage.tolerance)("write_file.bytes_written"),
            Tolerance::Exact
        );
    }
}
