//! How long a call takes and which part of tack takes it, as Markdown.
//!
//! Every tool is timed three ways: called over a running `--mcp`, its worker
//! run under `tack-exec`, and its worker run directly. What each adds to the
//! next is the adapter's and the sandbox's share. A hook is timed as a
//! harness waits for it: from starting the plugin to its verdict.

use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tack_core::{Grants, Isolation};
use tack_perf::{Binaries, Scenario, home};
use tack_plugin_grants::GrantsFile;
use tack_sandbox::sandbox;

use crate::measure::{Process, run, succeeded};

/// How many times each thing is timed.
const RUNS: usize = 50;

/// How many runs come first, untimed.
const WARMUP: usize = 5;

/// How long each run of one thing took, shortest first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Times(Vec<Duration>);

/// One thing to time.
type Run<'a> = &'a mut dyn FnMut() -> io::Result<()>;

/// Times each of `runs`, with `ready` before each left out. They take turns,
/// so a machine that slows down slows them all.
fn time<const N: usize>(
    mut ready: impl FnMut() -> io::Result<()>,
    mut runs: [Run<'_>; N],
) -> io::Result<[Times; N]> {
    let mut times = [const { Vec::new() }; N];
    for turn in 0..WARMUP.saturating_add(RUNS) {
        for (run, times) in runs.iter_mut().zip(&mut times) {
            ready()?;
            let start = Instant::now();
            run()?;
            if turn >= WARMUP {
                times.push(start.elapsed());
            }
        }
    }
    Ok(times.map(|mut times| {
        times.sort_unstable();
        Times(times)
    }))
}

impl Times {
    /// The time `percent` of the runs stayed within, in milliseconds.
    fn percentile(&self, percent: usize) -> f64 {
        let rank = self.0.len().saturating_mul(percent).div_ceil(100);
        self.0
            .get(rank.saturating_sub(1))
            .map_or(0.0, |time| time.as_secs_f64() * 1000.0)
    }
}

/// One tool's three timings.
#[derive(Debug)]
struct Layers {
    tool: &'static str,
    call: Times,
    sandboxed: Times,
    worker: Times,
}

/// Times every tool of `filesystem` and a hook of the `note-check` beside it.
///
/// # Errors
///
/// `note-check` not built, or a run failing.
pub fn report(binaries: &Binaries) -> io::Result<String> {
    let note_check = note_check(binaries)?;
    tack_perf::prepare(binaries)?;
    let grants = GrantsFile::locate("filesystem", |key| (key == "HOME").then(|| home().into()))
        .and_then(|file| file.load())
        .map_err(io::Error::other)?;

    let mut tools = Vec::new();
    for scenario in Scenario::ALL {
        if let (Some((tool, _)), Some(input)) = (scenario.call(), scenario.worker_input()) {
            let [call, sandboxed, worker] = layers(binaries, &grants, scenario, &input)?;
            tools.push(Layers {
                tool,
                call,
                sandboxed,
                worker,
            });
        }
    }
    let [hook] = hook(&note_check)?;

    Ok(markdown(&tools, &hook))
}

fn note_check(binaries: &Binaries) -> io::Result<PathBuf> {
    let path = binaries.filesystem.with_file_name("note-check");
    if path.is_file() {
        return Ok(path);
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "{} is not built: cargo build --release -p note-check",
            path.display()
        ),
    ))
}

/// Times `scenario`'s call in one running `--mcp`, from request to response,
/// and its worker with and without the sandbox, from start to reply.
fn layers(
    binaries: &Binaries,
    grants: &Grants,
    scenario: Scenario,
    worker_input: &str,
) -> io::Result<[Times; 3]> {
    let worker = |command| succeeded(Process::Worker, &run(command, worker_input)?);
    let mut sandboxed = || worker(sandboxed(binaries, grants)?);
    let mut direct = || worker(binaries.worker());

    let mut child = binaries
        .front()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let pipes = child.stdin.take().zip(child.stdout.take());
    let times = pipes
        .ok_or_else(|| io::Error::other("the front has no pipes"))
        .and_then(|(stdin, stdout)| {
            let mut call = session(stdin, BufReader::new(stdout), scenario)?;
            time(tack_perf::refill, [&mut call, &mut sandboxed, &mut direct])
        });
    // Its input is closed, so it exits, unless the session failed midway.
    if times.is_err() {
        let _ = child.kill();
    }
    child.wait()?;
    times
}

/// Opens an MCP session; each run of what it returns makes `scenario`'s call.
fn session(
    mut stdin: ChildStdin,
    mut stdout: BufReader<ChildStdout>,
    scenario: Scenario,
) -> io::Result<impl FnMut() -> io::Result<()>> {
    let input = scenario.mcp_input();
    let (opening, request) = input
        .trim_end()
        .rsplit_once('\n')
        .ok_or_else(|| io::Error::other("a session without a call"))?;
    let request = request.to_owned();
    writeln!(stdin, "{opening}")?;
    response(&mut stdout, 1)?;

    Ok(move || {
        writeln!(stdin, "{request}")?;
        succeeded(Process::Front, &response(&mut stdout, 2)?)
    })
}

/// The next line of `output` that answers request `id`.
fn response(output: &mut impl BufRead, id: u64) -> io::Result<String> {
    loop {
        let mut line = String::new();
        if output.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("no response to request {id}"),
            ));
        }
        let answers = serde_json::from_str::<Value>(&line)
            .is_ok_and(|message| message.get("id") == Some(&Value::from(id)));
        if answers {
            return Ok(line);
        }
    }
}

/// The worker under `tack-exec` with `grants`, as the front starts it.
fn sandboxed(binaries: &Binaries, grants: &Grants) -> io::Result<Command> {
    let direct = binaries.worker();
    let mut command = sandbox()
        .command(grants, &binaries.filesystem, &["--tack-worker"])
        .map_err(io::Error::other)?;
    for (key, value) in direct.get_envs() {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    Ok(command)
}

/// Times `note-check`'s `ToolBefore` on a write it denies, as Claude Code
/// runs it.
fn hook(note_check: &Path) -> io::Result<[Times; 1]> {
    let input = json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Write",
        "tool_input": { "file_path": "protected/a.md", "content": "hi" },
    })
    .to_string();

    time(
        || Ok(()),
        [&mut || {
            let mut command = Command::new(note_check);
            command
                .args(["--tack-hook", "claude", "ToolBefore"])
                .env("HOME", home())
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_STATE_HOME");
            denied(&run(command, &input)?)
        }],
    )
}

/// The hook ran to its own verdict: a failing one denies too.
fn denied(answer: &str) -> io::Result<()> {
    if answer.contains("protected/ is read-only") {
        Ok(())
    } else {
        Err(io::Error::other(format!("the hook failed: {answer}")))
    }
}

fn markdown(tools: &[Layers], hook: &Times) -> String {
    let mut text = format!(
        "## tack's overhead\n\n\
         Milliseconds, the median of {RUNS} runs. A call is its adapter, sandbox and worker.\n\n\
         | Tool | Call | p95 | Adapter | Sandbox | Worker |\n\
         | --- | ---: | ---: | ---: | ---: | ---: |\n"
    );
    for layers in tools {
        let [call, sandboxed, worker] =
            [&layers.call, &layers.sandboxed, &layers.worker].map(|times| times.percentile(50));
        let _ = writeln!(
            text,
            "| `{}` | {call:.1} | {:.1} | {:.1} | {:.1} | {worker:.1} |",
            layers.tool,
            layers.call.percentile(95),
            call - sandboxed,
            sandboxed - worker,
        );
    }
    let _ = write!(
        text,
        "\n| Hook | Median | p95 |\n| --- | ---: | ---: |\n| `ToolBefore` | {:.1} | {:.1} |\n",
        hook.percentile(50),
        hook.percentile(95),
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(millis: impl IntoIterator<Item = u64>) -> Times {
        Times(millis.into_iter().map(Duration::from_millis).collect())
    }

    #[test]
    fn runs_take_turns_and_only_those_after_the_warmup_are_timed() {
        let order = std::cell::RefCell::new(String::new());
        let note = |what| {
            order.borrow_mut().push(what);
            Ok(())
        };

        let [first, second] =
            time(|| note('.'), [&mut || note('a'), &mut || note('b')]).expect("timed");

        assert_eq!(*order.borrow(), ".a.b".repeat(55));
        assert_eq!((first.0.len(), second.0.len()), (50, 50));
        assert!(first.0.is_sorted());
    }

    #[test]
    fn a_failing_run_ends_the_timing() {
        let failed = time(|| Ok(()), [&mut || Err(io::Error::other("no"))]);

        assert!(failed.is_err_and(|error| error.to_string() == "no"));
    }

    #[test]
    fn a_call_s_shares_are_what_each_layer_adds() {
        let layers = Layers {
            tool: "read",
            call: times([9, 10, 30]),
            sandboxed: times([8, 8, 8]),
            worker: times([3, 3, 3]),
        };

        let report = markdown(&[layers], &times(1..=100));

        assert!(
            report.contains("\n| `read` | 10.0 | 30.0 | 2.0 | 5.0 | 3.0 |\n"),
            "{report}"
        );
        assert!(
            report.ends_with("\n| `ToolBefore` | 50.0 | 95.0 |\n"),
            "{report}"
        );
    }

    #[test]
    fn a_response_is_found_past_other_messages() {
        let output = "{\"method\":\"notifications/x\"}\n{\"id\":1}\n{\"id\":2,\"a\":0}\n";

        let mut lines = output.as_bytes();

        assert_eq!(
            response(&mut lines, 2).ok().as_deref(),
            Some("{\"id\":2,\"a\":0}\n")
        );
        assert!(response(&mut lines, 2).is_err(), "the output ended");
    }

    #[test]
    fn a_hook_that_failed_is_not_a_timing() {
        assert!(denied("note-check: protected/ is read-only (Write)").is_ok());
        assert!(denied("hook ToolBefore failed: worker_failed").is_err());
        assert!(denied("").is_err());
    }

    #[test]
    fn a_missing_note_check_is_named() {
        let binaries = Binaries {
            filesystem: PathBuf::from("/nonexistent/filesystem"),
            tack_exec: PathBuf::from("/nonexistent/tack-exec"),
        };

        assert!(
            report(&binaries)
                .is_err_and(|error| error.to_string().contains("note-check is not built"))
        );
    }
}
