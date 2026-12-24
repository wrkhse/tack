//! What the snapshots record, measured on the real binaries: Valgrind's
//! numbers from Gungraun's JSON, and peak RSS, binary sizes and files
//! written measured natively through the real `tack-exec` path.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

use nix::sys::resource::{UsageWho, getrusage};
use serde_json::Value;

use crate::snapshot::Values;
use tack_perf::{Binaries, ROOT, Scenario};

/// Callgrind's instructions and DHAT's heap numbers, by benchmark, from
/// `cargo bench -- --output-format=json`: one JSON object a line.
///
/// # Errors
///
/// A line that is not a benchmark Gungraun reports.
pub fn valgrind(json_lines: &str) -> io::Result<(Values, Values)> {
    let mut cpu = Values::new();
    let mut heap = Values::new();
    for line in json_lines.lines().filter(|line| !line.trim().is_empty()) {
        let bench: Value = serde_json::from_str(line).map_err(io::Error::other)?;
        let name = format!("{}.{}", text(&bench, "function_name")?, text(&bench, "id")?);
        for profile in bench
            .get("profiles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let metrics = profile.pointer("/data/total/metrics");
            let metric = |key: &str| {
                metrics
                    .and_then(|metrics| metrics.pointer(&format!("/{key}/values/new")))
                    .and_then(Value::as_u64)
                    .ok_or_else(|| invalid(format!("{name}: no {key}")))
            };
            match profile.get("tool").and_then(Value::as_str) {
                Some("Callgrind") => {
                    cpu.insert(format!("{name}.instructions"), metric("Ir")?);
                }
                Some("DHAT") => {
                    heap.insert(format!("{name}.total_bytes"), metric("TotalBytes")?);
                    heap.insert(format!("{name}.total_blocks"), metric("TotalBlocks")?);
                    heap.insert(format!("{name}.peak_bytes"), metric("AtTGmaxBytes")?);
                }
                other => return Err(invalid(format!("{name}: unexpected tool {other:?}"))),
            }
        }
    }
    if cpu.is_empty() {
        return Err(invalid("no benchmarks in Gungraun's output".to_owned()));
    }
    Ok((cpu, heap))
}

fn text<'a>(bench: &'a Value, key: &str) -> io::Result<&'a str> {
    bench[key]
        .as_str()
        .ok_or_else(|| invalid(format!("benchmark without {key}")))
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Which process a peak RSS belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    /// `filesystem --mcp` with its `tack-exec` and worker: the tree's peak.
    Front,
    /// The worker alone, run without the sandbox.
    Worker,
}

/// How many times each peak RSS is measured; the lowest counts. A run now
/// and then peaks about 2 MiB higher with no change to the plugin.
const RSS_RUNS: usize = 5;

/// Peak RSS of every scenario, front and worker, in KiB. Each run is a fresh
/// `tack-perf rss` process, since a process's children's peak only grows.
///
/// # Errors
///
/// A measurement failing.
pub fn memory(binaries: &Binaries) -> io::Result<Values> {
    let mut values = Values::new();
    for scenario in Scenario::ALL {
        for which in processes(scenario) {
            values.insert(
                format!("{}.{which}.peak_rss_kib", scenario.name()),
                lowest_rss(binaries, scenario, which)?,
            );
        }
    }
    Ok(values)
}

/// The processes measured for `scenario`: the cold start has no worker.
fn processes(scenario: Scenario) -> &'static [&'static str] {
    if scenario.call().is_some() {
        &["front", "worker"]
    } else {
        &["front"]
    }
}

fn lowest_rss(binaries: &Binaries, scenario: Scenario, which: &str) -> io::Result<u64> {
    let mut lowest = u64::MAX;
    for _ in 0..RSS_RUNS {
        lowest = lowest.min(rss_run(binaries, scenario, which)?);
    }
    Ok(lowest)
}

fn rss_run(binaries: &Binaries, scenario: Scenario, which: &str) -> io::Result<u64> {
    // Prepared here: the `grant` it runs would count as a child of `rss`.
    tack_perf::prepare(binaries)?;
    let out = Command::new(std::env::current_exe()?)
        .args(["rss", scenario.name(), which])
        .stderr(Stdio::inherit())
        .output()?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .map_err(|_| io::Error::other(format!("tack-perf rss {} {which} failed", scenario.name())))
}

/// Runs `scenario` in `process` once in the prepared workspace, checks
/// that it succeeded, and returns its children's peak RSS in KiB.
///
/// # Errors
///
/// The run failing or its call reporting an error.
pub fn rss(binaries: &Binaries, scenario: Scenario, process: Process) -> io::Result<u64> {
    let (command, input) = invocation(binaries, scenario, process)?;
    succeeded(process, &run(command, &input)?)?;
    let usage = getrusage(UsageWho::RUSAGE_CHILDREN).map_err(io::Error::from)?;
    u64::try_from(usage.max_rss()).map_err(io::Error::other)
}

/// The command that runs `scenario` in `process`, and what it reads.
fn invocation(
    binaries: &Binaries,
    scenario: Scenario,
    process: Process,
) -> io::Result<(Command, String)> {
    match process {
        Process::Front => Ok((binaries.front(), scenario.mcp_input())),
        Process::Worker => scenario
            .worker_input()
            .map(|input| (binaries.worker(), input))
            .ok_or_else(|| invalid("no worker for the cold start".to_owned())),
    }
}

/// Runs `command` on `input`; returns what it printed.
///
/// # Errors
///
/// It not starting, or exiting with a failure.
pub fn run(mut command: Command, input: &str) -> io::Result<String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "{command:?} exited {}",
            out.status
        )));
    }
    String::from_utf8(out.stdout).map_err(io::Error::other)
}

/// The call's reply carries no error: the front's response to id 2, or the
/// worker's reply line.
///
/// # Errors
///
/// The error, or output without the reply.
pub fn succeeded(process: Process, stdout: &str) -> io::Result<()> {
    let ok = stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|reply| match process {
            Process::Front => {
                reply.get("id") == Some(&Value::from(2))
                    && reply
                        .get("result")
                        .is_some_and(|result| result.get("isError") != Some(&Value::Bool(true)))
            }
            Process::Worker => reply.get("ok").is_some_and(Value::is_object),
        });
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(format!("the call failed: {stdout}")))
    }
}

/// The sizes of both binaries, and what each call writes in the workspace:
/// entries created or changed, and the bytes of those that are files.
///
/// # Errors
///
/// A run or a file system walk failing.
pub fn storage(binaries: &Binaries) -> io::Result<Values> {
    let mut values = sizes(binaries)?;
    for scenario in Scenario::ALL {
        if scenario.call().is_some() {
            let (count, bytes) = written_by(binaries, scenario)?;
            values.insert(format!("{}.files_written", scenario.name()), count);
            values.insert(format!("{}.bytes_written", scenario.name()), bytes);
        }
    }
    Ok(values)
}

fn sizes(binaries: &Binaries) -> io::Result<Values> {
    Ok(Values::from([
        (
            "filesystem.bytes".to_owned(),
            fs::metadata(&binaries.filesystem)?.len(),
        ),
        (
            "tack_exec.bytes".to_owned(),
            fs::metadata(&binaries.tack_exec)?.len(),
        ),
    ]))
}

/// What one call of `scenario` writes in a freshly prepared workspace.
fn written_by(binaries: &Binaries, scenario: Scenario) -> io::Result<(u64, u64)> {
    tack_perf::prepare(binaries)?;
    let before = entries(Path::new(ROOT), MAX_ENTRIES)?;
    call_front(binaries, scenario)?;
    written(&before, &entries(Path::new(ROOT), MAX_ENTRIES)?)
}

fn call_front(binaries: &Binaries, scenario: Scenario) -> io::Result<()> {
    succeeded(
        Process::Front,
        &run(binaries.front(), &scenario.mcp_input())?,
    )
}

type Entries = BTreeMap<PathBuf, Entry>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    file: bool,
    len: u64,
    modified: SystemTime,
}

/// The most entries the workspace may hold.
const MAX_ENTRIES: usize = 10_000;

/// Entries in `after` that are new, and files that changed: how many, and the
/// bytes of the files among them. A folder counts only when it is new, since
/// its time changes with what it holds.
fn written(before: &Entries, after: &Entries) -> io::Result<(u64, u64)> {
    let written: Vec<&Entry> = after
        .iter()
        .filter(|(path, entry)| {
            before
                .get(*path)
                .is_none_or(|old| entry.file && old != *entry)
        })
        .map(|(_, entry)| entry)
        .collect();
    let bytes = written
        .iter()
        .filter(|entry| entry.file)
        .map(|entry| entry.len)
        .sum();
    let count = u64::try_from(written.len()).map_err(io::Error::other)?;
    Ok((count, bytes))
}

/// The plugin's span log.
const SPANS: &str = "spans.jsonl";

/// The bytes of the span log `text` without the digits of its durations,
/// whose number changes with how long a call took.
fn untimed_len(text: &str) -> u64 {
    let digits: usize = text
        .split("\"duration_us\":")
        .skip(1)
        .map(|rest| rest.bytes().take_while(u8::is_ascii_digit).count())
        .sum();
    u64::try_from(text.len().saturating_sub(digits)).unwrap_or(u64::MAX)
}

/// Every entry under `root`, failing past `max`.
fn entries(root: &Path, max: usize) -> io::Result<Entries> {
    let mut found = Entries::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for item in fs::read_dir(&folder)? {
            let item = item?;
            let meta = item.metadata()?;
            if meta.is_dir() {
                pending.push(item.path());
            }
            let len = if item.file_name() == SPANS {
                untimed_len(&fs::read_to_string(item.path())?)
            } else {
                meta.len()
            };
            let entry = Entry {
                file: meta.is_file(),
                len,
                modified: meta.modified()?,
            };
            found.insert(item.path(), entry);
            if found.len() > max {
                return Err(io::Error::other(format!(
                    "over {max} entries under {}",
                    root.display()
                )));
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(function: &str, id: &str, profiles: &Value) -> String {
        serde_json::json!({"function_name": function, "id": id, "profiles": profiles}).to_string()
    }

    fn metric(value: u64) -> Value {
        serde_json::json!({"values": {"new": value}})
    }

    #[test]
    fn valgrind_reads_instructions_and_heap_by_benchmark() {
        let profiles = serde_json::json!([
            {"tool": "Callgrind", "data": {"total": {"metrics": {"Ir": metric(1234)}}}},
            {"tool": "DHAT", "data": {"total": {"metrics": {
                "TotalBytes": metric(10), "TotalBlocks": metric(2), "AtTGmaxBytes": metric(7),
            }}}},
        ]);
        let json = format!(
            "{}\n\n{}\n",
            bench("front", "cold_start", &profiles),
            bench("worker", "edit_file", &profiles)
        );
        let (cpu, heap) = valgrind(&json).expect("parsed");
        assert_eq!(cpu.get("front.cold_start.instructions"), Some(&1234));
        assert_eq!(cpu.get("worker.edit_file.instructions"), Some(&1234));
        assert_eq!(cpu.len(), 2);
        assert_eq!(heap.get("worker.edit_file.total_bytes"), Some(&10));
        assert_eq!(heap.get("worker.edit_file.total_blocks"), Some(&2));
        assert_eq!(heap.get("worker.edit_file.peak_bytes"), Some(&7));
        assert_eq!(heap.len(), 6);
    }

    #[test]
    fn valgrind_refuses_what_gungraun_does_not_report() {
        let callgrind = |metrics: Value| serde_json::json!([{"tool": "Callgrind", "data": {"total": {"metrics": metrics}}}]);
        let no_ir = bench("front", "x", &callgrind(serde_json::json!({})));
        assert!(
            valgrind(&no_ir)
                .expect_err("no Ir")
                .to_string()
                .contains("front.x: no Ir")
        );
        let tool = bench("front", "x", &serde_json::json!([{"tool": "Memcheck"}]));
        assert!(
            valgrind(&tool)
                .expect_err("tool")
                .to_string()
                .contains("unexpected tool")
        );
        let unnamed = serde_json::json!({"id": "x"}).to_string();
        assert!(
            valgrind(&unnamed)
                .expect_err("unnamed")
                .to_string()
                .contains("without function_name")
        );
        assert!(
            valgrind("")
                .expect_err("empty")
                .to_string()
                .contains("no benchmarks")
        );
        assert!(valgrind("not json").is_err());
    }

    #[test]
    fn run_feeds_the_input_and_fails_on_a_failing_exit() {
        assert_eq!(run(Command::new("cat"), "in\n").expect("cat"), "in\n");
        let failed = run(Command::new("false"), "").expect_err("false");
        assert!(failed.to_string().contains("exited"), "{failed}");
    }

    #[test]
    fn the_cold_start_has_no_worker_to_run() {
        assert_eq!(processes(Scenario::ColdStart), ["front"]);
        assert_eq!(processes(Scenario::WriteFile), ["front", "worker"]);
        let binaries = Binaries {
            filesystem: PathBuf::from("/r/filesystem"),
            tack_exec: PathBuf::from("/r/tack-exec"),
        };
        let (front, input) =
            invocation(&binaries, Scenario::ColdStart, Process::Front).expect("front");
        assert_eq!(front.get_program(), binaries.front().get_program());
        assert_eq!(input, Scenario::ColdStart.mcp_input());
        let (worker, input) =
            invocation(&binaries, Scenario::EditFile, Process::Worker).expect("worker");
        assert_eq!(
            worker.get_args().collect::<Vec<_>>(),
            binaries.worker().get_args().collect::<Vec<_>>()
        );
        assert_eq!(Some(input), Scenario::EditFile.worker_input());
        assert!(invocation(&binaries, Scenario::ColdStart, Process::Worker).is_err());
    }

    #[test]
    fn sizes_are_the_two_binaries_lengths() {
        let folder =
            std::env::temp_dir().join(format!("tack-perf-test-sizes-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let binaries = Binaries {
            filesystem: folder.join("f"),
            tack_exec: folder.join("t"),
        };
        assert!(sizes(&binaries).is_err(), "missing binaries");
        fs::write(&binaries.filesystem, "abc").expect("f");
        fs::write(&binaries.tack_exec, "de").expect("t");
        assert_eq!(
            sizes(&binaries).expect("sizes"),
            Values::from([
                ("filesystem.bytes".to_owned(), 3),
                ("tack_exec.bytes".to_owned(), 2)
            ])
        );
        fs::remove_dir_all(folder).expect("clean up");
    }

    #[test]
    fn a_call_succeeds_only_on_a_reply_without_an_error() {
        let front = |line: &str| {
            succeeded(
                Process::Front,
                &format!("{{\"id\":1,\"result\":{{}}}}\n{line}\n"),
            )
        };
        assert!(front(r#"{"id":2,"result":{"content":[]}}"#).is_ok());
        assert!(front(r#"{"id":2,"result":{"isError":false}}"#).is_ok());
        assert!(front(r#"{"id":2,"result":{"isError":true}}"#).is_err());
        assert!(front(r#"{"id":2,"error":{"code":-1}}"#).is_err());
        assert!(front(r#"{"id":3,"result":{}}"#).is_err());
        assert!(succeeded(Process::Worker, r#"{"ok":{"text":"hi"}}"#).is_ok());
        assert!(succeeded(Process::Worker, r#"{"err":{"code":"x","message":"y"}}"#).is_err());
        assert!(succeeded(Process::Worker, r#"{"ok":"text"}"#).is_err());
    }

    fn entry(file: bool, len: u64, seconds: u64) -> Entry {
        Entry {
            file,
            len,
            modified: SystemTime::UNIX_EPOCH
                .checked_add(std::time::Duration::from_secs(seconds))
                .expect("a time"),
        }
    }

    #[test]
    fn written_counts_new_entries_and_changed_files_only() {
        let before: Entries = [
            ("work".into(), entry(false, 0, 1)),
            ("work/same.md".into(), entry(true, 3, 1)),
            ("work/edited.md".into(), entry(true, 4, 1)),
        ]
        .into();
        let mut after = before.clone();
        assert_eq!(written(&before, &after).expect("counted"), (0, 0));
        after.insert("work".into(), entry(false, 0, 2));
        assert_eq!(
            written(&before, &after).expect("counted"),
            (0, 0),
            "a folder's time alone"
        );
        after.insert("work/edited.md".into(), entry(true, 5, 2));
        after.insert("work/new.md".into(), entry(true, 6, 2));
        after.insert("work/made".into(), entry(false, 0, 2));
        assert_eq!(written(&before, &after).expect("counted"), (3, 11));
    }

    #[test]
    fn a_span_log_counts_the_same_however_long_its_calls_took() {
        let root =
            std::env::temp_dir().join(format!("tack-perf-test-spans-{}", std::process::id()));
        fs::create_dir_all(&root).expect("folder");
        let len = |text: &str| {
            fs::write(root.join(SPANS), text).expect("spans");
            entries(&root, 1).expect("walked")[&root.join(SPANS)].len
        };

        let quick = len("{\"duration_us\":7,\"a\":1}\n{\"duration_us\":8}\n");
        let slow = len("{\"duration_us\":70000,\"a\":1}\n{\"duration_us\":800}\n");
        let more = len("{\"duration_us\":7,\"a\":12}\n{\"duration_us\":8}\n");

        assert_eq!((quick, slow, more), (40, 40, 41));
        fs::remove_dir_all(root).expect("clean up");
    }

    #[test]
    fn entries_walks_every_folder_within_its_limit() {
        let root =
            std::env::temp_dir().join(format!("tack-perf-test-entries-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("a/b")).expect("folders");
        fs::write(root.join("a/b/c.md"), "abc").expect("file");
        let found = entries(&root, 3).expect("walked");
        assert_eq!(found.len(), 3);
        let file = &found[&root.join("a/b/c.md")];
        assert!(file.file);
        assert_eq!(file.len, 3);
        assert!(!found[&root.join("a/b")].file);
        let over = entries(&root, 2).expect_err("over the limit");
        assert!(
            over.to_string().starts_with("over 2 entries under"),
            "{over}"
        );
        fs::remove_dir_all(root).expect("clean up");
    }
}
