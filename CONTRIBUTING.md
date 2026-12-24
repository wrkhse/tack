# Contributing

## One-time local setup

Enable this repository's pre-commit hook once per checkout:

```sh
git config core.hooksPath .githooks
```

On each commit the hook formats only staged files: rustfmt (edition 2024) on staged
.rs paths, and tidy v2.0.0 on the other staged files using the repository's
tidy.json, then re-stages them. tidy skips file types it does
not recognize, and the hook leaves binary files (those git counts no lines in) to
it untouched. A recognized file it cannot parse, a partially staged file, or a tidy
download/checksum/platform failure stops the commit with a named reason. It runs no
clippy, compile or tests. The tidy pins are plain data in .github/tidy.env; the
binary is verified by SHA-256 on first use and the cached archive is verified on
every run at `~/.cache/wrkhse/tidy-<sha>/`. CI runs the hook selftest on Ubuntu and
macOS on pull requests that change hook paths, on pushes to main, daily on main, and
on demand. The hook is opt-in; it never runs unless you enable it as above.

## CRAP scores

CI's crap job scores each function's cyclomatic complexity against its line
coverage with [cargo-crap](https://github.com/minikin/cargo-crap) 0.11.0 and
[cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) 0.9.4, both dev
tools. It fails when a score rises above `crap-baseline.json`, a new function
scores above 30, or a structural signal (nesting, bumps, boolean operators,
stubs) rises on a function, or a new function has a stub or panic site. `.cargo-crap.toml` holds the settings. To score the tree
locally:

```sh
rustup component add llvm-tools
cargo install cargo-llvm-cov --version 0.9.4 --locked
cargo install cargo-crap --version 0.11.0 --locked

cargo llvm-cov --workspace --exclude filesystem --locked \
  --lcov --output-path lcov.info
cargo crap --workspace --lcov lcov.info --baseline crap-baseline.json
```

Scores depend on the platform, since some code runs only on Linux or macOS, so
the baseline comes from CI's Linux run. When a change lowers scores, download the
run's `crap-report` artifact and commit its `crap-report.json` as
`crap-baseline.json`:

```sh
gh run download <run-id> -n crap-report
mv crap-report.json crap-baseline.json
```

## Performance snapshots

CI's `perf` job measures the `filesystem` plugin (instructions, heap, peak RSS,
binary sizes, files written) and fails when a number leaves its tolerance. A change
that moves one commits the updated file from the job's `perf-snapshots` artifact
into `crates/perf/snapshots/`. [crates/perf/README.md](crates/perf/README.md) has
the details and the local commands. The job's summary also reports each tool's
latency by layer; no number there fails it.
