//! Instruction counts (Callgrind) and heap use (DHAT) for each scenario.
//!
//! `front` runs `filesystem --mcp` through its real `tack-exec` path,
//! which Valgrind does not follow: the sandbox refuses Valgrind's own
//! re-exec of the worker. `worker` runs the same call's worker directly,
//! without the sandbox.

use gungraun::{
    BinaryBenchmarkConfig, Dhat, Pipe, Stdin, binary_benchmark, binary_benchmark_group, main,
};
use tack_perf::{Binaries, Scenario};

#[expect(
    clippy::expect_used,
    reason = "a benchmark whose binaries are missing has nothing to measure"
)]
fn binaries() -> Binaries {
    Binaries::release().expect("filesystem and tack-exec built")
}

#[expect(
    clippy::expect_used,
    reason = "a benchmark whose workspace cannot be prepared has nothing to measure"
)]
fn prepare_front(scenario: Scenario) {
    tack_perf::prepare(&binaries()).expect("prepare the workspace");
    print!("{}", scenario.mcp_input());
}

#[expect(
    clippy::expect_used,
    reason = "a benchmark whose workspace cannot be prepared has nothing to measure"
)]
fn prepare_worker(scenario: Scenario) {
    tack_perf::prepare(&binaries()).expect("prepare the workspace");
    print!("{}", scenario.worker_input().unwrap_or_default());
}

fn command(command: &std::process::Command) -> gungraun::Command {
    let mut bench = gungraun::Command::new(command.get_program());
    bench.args(command.get_args());
    // Gungraun clears the environment, so only the variables set remain.
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            bench.env(key, value);
        }
    }
    bench.stdin(Stdin::Setup(Pipe::Stdout)).build()
}

#[binary_benchmark(setup = prepare_front)]
#[bench::cold_start(Scenario::ColdStart)]
#[bench::read_text_file(Scenario::ReadTextFile)]
#[bench::list_directory(Scenario::ListDirectory)]
#[bench::search_files(Scenario::SearchFiles)]
#[bench::write_file(Scenario::WriteFile)]
#[bench::create_directory(Scenario::CreateDirectory)]
#[bench::edit_file(Scenario::EditFile)]
fn front(scenario: Scenario) -> gungraun::Command {
    let _ = scenario;
    command(&binaries().front())
}

#[binary_benchmark(setup = prepare_worker)]
#[bench::read_text_file(Scenario::ReadTextFile)]
#[bench::list_directory(Scenario::ListDirectory)]
#[bench::search_files(Scenario::SearchFiles)]
#[bench::write_file(Scenario::WriteFile)]
#[bench::create_directory(Scenario::CreateDirectory)]
#[bench::edit_file(Scenario::EditFile)]
fn worker(scenario: Scenario) -> gungraun::Command {
    let _ = scenario;
    command(&binaries().worker())
}

binary_benchmark_group!(name = calls; benchmarks = front, worker);

main!(
    config = BinaryBenchmarkConfig::default()
        .valgrind_args(["--trace-children=yes", "--trace-children-skip=*/tack-exec"])
        .tool(Dhat::default());
    binary_benchmark_groups = calls
);
