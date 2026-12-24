# tack-perf

Measures what the `filesystem` plugin costs and checks the numbers against
the snapshots in [`snapshots/`](snapshots). A change that moves a number
past its tolerance fails CI's `perf` job until the snapshot is updated in the
same pull request.

```mermaid
flowchart LR
    B["cargo bench --bench calls<br/>Callgrind + DHAT"] -->|"JSON lines"| C["tack-perf check"]
    C -->|"rss, files written"| F["filesystem --mcp<br/>tack-exec, worker"]
    C --> S["snapshots/*.toml"]
    C --> M["target/perf-snapshots/"]
```

| Snapshot       | Numbers                                                                  | Tolerance |
| -------------- | ------------------------------------------------------------------------ | --------- |
| `cpu.toml`     | Instructions per run (Callgrind)                                         | 1%        |
| `heap.toml`    | Heap bytes and blocks allocated, and bytes live at the peak (DHAT)       | exact     |
| `memory.toml`  | Peak RSS in KiB, the lowest of five runs                                 | 10%       |
| `storage.toml` | Release sizes of `filesystem` and `tack-exec`; entries and bytes written | 2%; exact |

Seven scenarios, from a freshly prepared workspace in `/tmp/tack-perf`: the
cold start (`--mcp`, initialize and list the tools) and one call of each tool.

- **front** is `filesystem --mcp` through its real `tack-exec` path. Under
  Valgrind it is measured without the worker: the sandbox refuses Valgrind's
  re-exec of it, so Valgrind skips `tack-exec` and what it runs. Its peak RSS
  covers the whole tree, the sandboxed worker included.
- **worker** is the same call's worker, `filesystem --tack-worker`, run
  directly without the sandbox.
- **bytes written** counts the plugin's span log without the digits of its
  durations, since those change with the runner's speed.

| Module            | Role                                                              |
| ----------------- | ----------------------------------------------------------------- |
| `lib.rs`          | `Scenario`, the binaries, and `prepare` for the workspace         |
| `benches/calls`   | Gungraun binary benchmarks: Callgrind and DHAT for every scenario |
| `src/overhead.rs` | Times each tool, layer and hook, as Markdown                      |
| `src/measure.rs`  | Reads Gungraun's JSON; measures peak RSS, sizes and files written |
| `src/snapshot.rs` | The `key = value` files and their tolerances                      |

## Running it

Linux only, with Valgrind 3.25 or later (Landlock) and the matching runner:

```bash
cargo install --locked gungraun-runner --version 0.20.1
cargo build --release -p filesystem -p tack-exec -p tack-perf
cargo bench -p tack-perf --bench calls -- --output-format=json > /tmp/gungraun.json
target/release/tack-perf check /tmp/gungraun.json   # fails on a number out of tolerance
target/release/tack-perf bless /tmp/gungraun.json   # writes snapshots/ from this run
```

The committed numbers come from CI's x86_64 runner. When the `perf` job
fails, its `perf-snapshots` artifact holds the measured files: copy them into
`snapshots/` and commit them with the change that moved them.

Wall-clock times are noise on shared runners, so nothing fails on them:

```bash
cargo build --release -p note-check
target/release/tack-perf overhead   # latency by tool, layer and hook, as Markdown
target/release/tack-perf wall   # hyperfine, 10 runs a scenario after 3 warmups
```

CI's `perf` job adds the `overhead` report to its run summary. It splits a
tool's call into its parts, each the difference between two medians, and runs
on macOS too:

- **adapter**: the call over a running `--mcp`, less its sandboxed worker.
- **sandbox**: that worker under `tack-exec`, less the same worker without it.
- **worker**: the worker run directly, from its start to its reply.

The hook is `note-check`'s `ToolBefore`, timed as Claude Code waits for it:
the plugin's start, its sandboxed worker and the verdict.
