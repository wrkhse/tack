//! `tack-perf`: measures the filesystem plugin and checks the numbers
//! against the snapshots committed in `crates/perf/snapshots/`.
//!
//! ```text
//! tack-perf check <gungraun.json>   compare; fail on a number out of tolerance
//! tack-perf bless <gungraun.json>   write the measured numbers as the snapshots
//! tack-perf overhead                latency by tool, layer and hook, as Markdown
//! tack-perf wall                    wall-clock times with hyperfine (local only)
//! ```

mod measure;
mod overhead;
mod snapshot;

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use measure::Process;
use snapshot::{Change, Snapshot, Tolerance, Values};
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
    match parse(&args).and_then(|task| execute(&Binaries::release()?, task)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("tack-perf: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Task {
    Check { json: PathBuf, bless: bool },
    Rss(Scenario, Process),
    Prepare,
    Overhead,
    Wall,
}

fn parse(args: &[OsString]) -> io::Result<Task> {
    let words: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
    match words.as_slice() {
        [verb @ ("check" | "bless"), json] => Ok(Task::Check {
            json: PathBuf::from(json),
            bless: *verb == "bless",
        }),
        ["rss", scenario, which] => Ok(Task::Rss(parse_scenario(scenario)?, parse_process(which)?)),
        ["prepare"] => Ok(Task::Prepare),
        ["overhead"] => Ok(Task::Overhead),
        ["wall"] => Ok(Task::Wall),
        _ => Err(usage(
            "tack-perf check|bless <gungraun.json> | overhead | wall",
        )),
    }
}

fn execute(binaries: &Binaries, task: Task) -> io::Result<ExitCode> {
    match task {
        Task::Check { json, bless } => check(binaries, &json, bless),
        Task::Rss(scenario, process) => print_rss(binaries, scenario, process),
        Task::Prepare => prepare(binaries),
        Task::Overhead => print_overhead(binaries),
        Task::Wall => wall(binaries),
    }
}

fn prepare(binaries: &Binaries) -> io::Result<ExitCode> {
    tack_perf::prepare(binaries)?;
    Ok(ExitCode::SUCCESS)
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

fn parse_process(which: &str) -> io::Result<Process> {
    match which {
        "front" => Ok(Process::Front),
        "worker" => Ok(Process::Worker),
        other => Err(usage(&format!("not front or worker: {other}"))),
    }
}

fn print_rss(binaries: &Binaries, scenario: Scenario, process: Process) -> io::Result<ExitCode> {
    println!("{}", measure::rss(binaries, scenario, process)?);
    Ok(ExitCode::SUCCESS)
}

fn print_overhead(binaries: &Binaries) -> io::Result<ExitCode> {
    print!("{}", overhead::report(binaries)?);
    Ok(ExitCode::SUCCESS)
}

/// Measures everything, writes it to `target/perf-snapshots/`, and compares
/// it with the committed snapshots, or replaces them when `bless`.
fn check(binaries: &Binaries, json: &Path, bless: bool) -> io::Result<ExitCode> {
    let measured = measure_all(binaries, json)?;
    let committed_folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("snapshots");
    write_all(&measured_folder(binaries), &measured)?;
    if bless {
        return write_all(&committed_folder, &measured).map(|()| ExitCode::SUCCESS);
    }
    Ok(verdict(&compare_all(&committed_folder, &measured)?))
}

fn measure_all(binaries: &Binaries, json: &Path) -> io::Result<[Values; 4]> {
    let (cpu, heap) = measure::valgrind(&fs::read_to_string(json)?)?;
    Ok([
        cpu,
        heap,
        measure::memory(binaries)?,
        measure::storage(binaries)?,
    ])
}

fn write_all(folder: &Path, measured: &[Values; 4]) -> io::Result<()> {
    for (snapshot, values) in SNAPSHOTS.iter().zip(measured) {
        snapshot.write(folder, values)?;
    }
    println!("wrote {}", folder.display());
    Ok(())
}

/// Every change from the snapshots in `folder`, printed as it is found.
fn compare_all(folder: &Path, measured: &[Values; 4]) -> io::Result<Vec<Change>> {
    let mut changes = Vec::new();
    for (snapshot, values) in SNAPSHOTS.iter().zip(measured) {
        for change in snapshot.compare(&snapshot.read(folder)?, values) {
            println!("{}: {change}", snapshot.file);
            changes.push(change);
        }
    }
    Ok(changes)
}

fn verdict(changes: &[Change]) -> ExitCode {
    if snapshot::passes(changes) {
        return ExitCode::SUCCESS;
    }
    println!(
        "a number moved out of tolerance or a key changed: run tack-perf bless and commit crates/perf/snapshots/"
    );
    ExitCode::FAILURE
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
    let inputs = Path::new(tack_perf::ROOT).with_extension("inputs");
    fs::create_dir_all(&inputs)?;
    for scenario in Scenario::ALL {
        if !time(binaries, scenario, &inputs)? {
            return Ok(ExitCode::FAILURE);
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Times `scenario` with hyperfine; whether hyperfine succeeded.
fn time(binaries: &Binaries, scenario: Scenario, inputs: &Path) -> io::Result<bool> {
    let me = std::env::current_exe()?;
    let input = inputs.join(format!("{}.jsonl", scenario.name()));
    fs::write(&input, scenario.mcp_input())?;
    Ok(hyperfine(&me, binaries, scenario, &input)
        .status()?
        .success())
}

fn hyperfine(me: &Path, binaries: &Binaries, scenario: Scenario, input: &Path) -> Command {
    let mut command = Command::new("hyperfine");
    command
        .args(["--warmup", "3", "--runs", "10", "--shell", "none"])
        .arg("--command-name")
        .arg(scenario.name())
        .arg("--prepare")
        .arg(format!("{} prepare", me.display()))
        .arg("--input")
        .arg(input)
        .arg(format!(
            "env HOME={} {} --mcp",
            tack_perf::home().display(),
            binaries.filesystem.display()
        ));
    command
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

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_command_line_names_one_task() {
        assert_eq!(
            parse(&args(&["check", "g.json"])).ok(),
            Some(Task::Check {
                json: PathBuf::from("g.json"),
                bless: false
            })
        );
        assert_eq!(
            parse(&args(&["bless", "g.json"])).ok(),
            Some(Task::Check {
                json: PathBuf::from("g.json"),
                bless: true
            })
        );
        assert_eq!(
            parse(&args(&["rss", "edit_file", "worker"])).ok(),
            Some(Task::Rss(Scenario::EditFile, Process::Worker))
        );
        assert_eq!(
            parse(&args(&["rss", "cold_start", "front"])).ok(),
            Some(Task::Rss(Scenario::ColdStart, Process::Front))
        );
        assert_eq!(parse(&args(&["prepare"])).ok(), Some(Task::Prepare));
        assert_eq!(parse(&args(&["overhead"])).ok(), Some(Task::Overhead));
        assert_eq!(parse(&args(&["wall"])).ok(), Some(Task::Wall));
        for wrong in [
            &["rss", "edit_file", "both"][..],
            &["check"],
            &["wall", "x"],
            &[],
        ] {
            assert!(parse(&args(wrong)).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn snapshots_are_written_then_compared_by_tolerance() {
        let folder = std::env::temp_dir().join(format!("tack-perf-main-{}", std::process::id()));
        let one = |key: &str, value| Values::from([(key.to_owned(), value)]);
        let measured = [one("i", 100), one("h", 7), one("r", 50), one("s", 9)];
        write_all(&folder, &measured).expect("write");
        assert_eq!(compare_all(&folder, &measured).expect("same"), []);
        assert_eq!(verdict(&[]), ExitCode::SUCCESS);

        let moved = [one("i", 101), one("h", 8), one("r", 50), one("s", 9)];
        let changes = compare_all(&folder, &moved).expect("moved");
        assert_eq!(
            changes.iter().map(Change::allowed).collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(verdict(&changes), ExitCode::FAILURE);
        fs::remove_dir_all(&folder).expect("clean up");
        assert!(compare_all(&folder, &measured).is_err(), "no snapshots");
    }

    #[test]
    fn hyperfine_prepares_and_times_the_front_with_the_scenario_input() {
        let binaries = Binaries {
            filesystem: PathBuf::from("/r/filesystem"),
            tack_exec: PathBuf::from("/r/tack-exec"),
        };
        let command = hyperfine(
            Path::new("/r/tack-perf"),
            &binaries,
            Scenario::WriteFile,
            Path::new("/i.jsonl"),
        );
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(command.get_program(), "hyperfine");
        assert_eq!(
            &args[..10],
            [
                "--warmup",
                "3",
                "--runs",
                "10",
                "--shell",
                "none",
                "--command-name",
                "write_file",
                "--prepare",
                "/r/tack-perf prepare"
            ]
        );
        assert_eq!(&args[10..12], ["--input", "/i.jsonl"]);
        assert!(
            args[12].ends_with(" /r/filesystem --mcp") && args[12].starts_with("env HOME="),
            "{}",
            args[12]
        );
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
