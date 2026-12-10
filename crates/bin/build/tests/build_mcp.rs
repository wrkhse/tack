//! `tack build <plugin> --target mcp`: the plugin becomes one binary with
//! `tack-exec` beside it, and the built binary confines its writes.
//!
//! The `filesystem` build is `#[ignore]`d and runs in CI's e2e job: it
//! compiles the plugin in release, which a mutant of any SDK crate would
//! redo for every mutant. Small packages of their own prove the rest.

#![cfg(test)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Held to write a file this test runs, and shared to start a process.
///
/// A child forked by one test holds every open descriptor of this process
/// until it execs, including another test's descriptor still writing a copy
/// of a binary; exec of that copy then fails with "Text file busy" (ETXTBSY).
/// Writing only while no process is being started closes that window.
static SPAWN: RwLock<()> = RwLock::new(());

/// `command`'s output, started while no executable is being written.
fn output(command: &mut Command) -> std::io::Result<Output> {
    let _spawning = SPAWN
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    command.output()
}

/// Copies an executable while no process is being started.
fn copy_executable(from: &Path, to: &Path) {
    let _writing = SPAWN
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    fs::copy(from, to).expect("copy executable");
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "tack-build-mcp-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch folder");
        Self(fs::canonicalize(&dir).expect("canonical scratch"))
    }

    /// A copy of `tack` alone in its own folder, so nothing sits beside it.
    fn lone_tack(&self) -> PathBuf {
        let bin = self.0.join("bin");
        fs::create_dir_all(&bin).expect("bin folder");
        let tack = bin.join("tack");
        copy_executable(Path::new(env!("CARGO_BIN_EXE_tack")), &tack);
        tack
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn all(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/filesystem")
}

/// `tack-exec` built in a target folder of its own, so this test never
/// races another for the workspace's uplifted binaries.
fn tack_exec(scratch: &Scratch) -> PathBuf {
    let target = scratch.0.join("exec-target");
    let out = output(
        Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "tack-exec", "--target-dir"])
            .arg(&target),
    )
    .expect("run cargo build");
    assert!(out.status.success(), "building tack-exec: {}", all(&out));
    target.join("debug")
}

/// A package at `dir` named `name` with `bins`, each printing its name.
fn package(dir: &Path, name: &str, bins: &[&str]) {
    let mut manifest = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
    );
    fs::create_dir_all(dir.join("src/bin")).expect("package folders");
    for bin in bins {
        write!(
            manifest,
            "\n[[bin]]\nname = \"{bin}\"\npath = \"src/bin/{bin}.rs\"\n"
        )
        .expect("manifest text");
        fs::write(
            dir.join(format!("src/bin/{bin}.rs")),
            format!("fn main() {{ println!(\"{bin}\"); }}\n"),
        )
        .expect("bin source");
    }
    fs::write(dir.join("Cargo.toml"), manifest).expect("manifest");
}

/// `tack build <dir> --target mcp` with a stand-in `tack-exec` beside `tack`.
fn build_with_exec(scratch: &Scratch, dir: &Path) -> (Output, PathBuf) {
    let tack = scratch.lone_tack();
    fs::write(scratch.0.join("bin/tack-exec"), "exec").expect("tack-exec stand-in");
    let dist = scratch.0.join("dist");

    let out = output(
        Command::new(tack)
            .arg("build")
            .arg(dir)
            .args(["--target", "mcp", "--out"])
            .arg(&dist)
            .env("CARGO", env!("CARGO"))
            .env("CARGO_TARGET_DIR", scratch.0.join("target")),
    )
    .expect("run tack build");
    (out, dist)
}

#[test]
fn a_package_with_one_binary_is_copied_with_tack_exec_beside_it() {
    let scratch = Scratch::new("one-bin");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["probe"]);

    let (out, dist) = build_with_exec(&scratch, &dir);

    assert!(out.status.success(), "tack build failed: {}", all(&out));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            dist.join("probe").display().to_string(),
            dist.join("tack-exec").display().to_string()
        ]
    );
    assert_eq!(
        fs::read_to_string(dist.join("tack-exec")).expect("copied"),
        "exec"
    );
    let probe = output(&mut Command::new(dist.join("probe"))).expect("run probe");
    assert_eq!(String::from_utf8_lossy(&probe.stdout), "probe\n");
}

#[test]
fn a_package_with_two_binaries_is_refused_by_name() {
    let scratch = Scratch::new("two-bins");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["one", "two"]);

    let (out, dist) = build_with_exec(&scratch, &dir);

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(
        all(&out).contains("plugin_binaries:the package has 2 binaries, not one"),
        "{}",
        all(&out)
    );
    assert!(!dist.exists());
}

#[test]
fn a_definition_the_plugin_refuses_fails_the_build_by_name_before_copying() {
    let scratch = Scratch::new("definition");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["probe"]);
    fs::write(
        dir.join("src/bin/probe.rs"),
        "fn main() {\n    if std::env::args().nth(1).as_deref() == Some(\"--tack-check\") {\n        \
         eprintln!(\"Error: probe: tool write_file declared twice\");\n        \
         std::process::exit(1);\n    }\n}\n",
    )
    .expect("refusing source");

    let (out, dist) = build_with_exec(&scratch, &dir);

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(
        all(&out)
            .contains("tack: definition:probe: tool write_file declared twice (exit status: 1)"),
        "{}",
        all(&out)
    );
    assert!(!dist.exists());
}

#[test]
fn each_hook_a_harness_lacks_is_a_warning_and_the_build_goes_on() {
    let scratch = Scratch::new("missing-hook");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["probe"]);
    fs::write(
        dir.join("src/bin/probe.rs"),
        "fn main() {\n    println!(\"probe\");\n    \
         println!(\"missing-hook probe: hook Ask has no event in pi\");\n}\n",
    )
    .expect("checking source");

    let (out, dist) = build_with_exec(&scratch, &dir);

    assert!(out.status.success(), "{}", all(&out));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let warnings: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("warning: "))
        .collect();
    assert_eq!(
        warnings,
        ["warning: probe: hook Ask has no event in pi"],
        "{stderr}"
    );
    assert!(dist.join("probe").is_file());
}

#[test]
fn a_tack_exec_only_on_path_is_not_used() {
    let scratch = Scratch::new("exec-on-path");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["probe"]);
    let tack = scratch.lone_tack();
    let on_path = scratch.0.join("path");
    fs::create_dir_all(&on_path).expect("path folder");
    fs::write(on_path.join("tack-exec"), "exec").expect("tack-exec on PATH");
    let rest = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(std::iter::once(on_path).chain(std::env::split_paths(&rest)))
        .expect("a PATH");

    let out = output(
        Command::new(tack)
            .arg("build")
            .arg(&dir)
            .args(["--target", "mcp", "--out"])
            .arg(scratch.0.join("dist"))
            .env("PATH", path),
    )
    .expect("run tack build");

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(
        all(&out).contains("tack_exec_missing:tack-exec is not beside"),
        "{}",
        all(&out)
    );
}

#[test]
fn a_package_that_does_not_compile_fails_with_cargo() {
    let scratch = Scratch::new("broken");
    let dir = scratch.0.join("plugin");
    package(&dir, "plugin", &["probe"]);
    fs::write(dir.join("src/bin/probe.rs"), "fn main() {").expect("broken source");

    let (out, dist) = build_with_exec(&scratch, &dir);

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(
        all(&out).contains("tack: cargo:cargo build exit status"),
        "{}",
        all(&out)
    );
    assert!(!dist.exists());
}

#[test]
#[ignore = "release-builds fixtures/filesystem; CI's e2e job runs it"]
fn a_plugin_builds_into_one_binary_that_refuses_an_ungranted_write() {
    let scratch = Scratch::new("filesystem");
    let exec_dir = tack_exec(&scratch);
    let tack = scratch.lone_tack();
    copy_executable(
        &exec_dir.join("tack-exec"),
        &scratch.0.join("bin/tack-exec"),
    );
    let dist = scratch.0.join("dist");

    let out = output(
        Command::new(tack)
            .arg("build")
            .arg(fixture())
            .args(["--target", "mcp", "--out"])
            .arg(&dist)
            .env("CARGO", env!("CARGO")),
    )
    .expect("run tack build");
    assert!(out.status.success(), "tack build failed: {}", all(&out));

    let printed = String::from_utf8_lossy(&out.stdout);
    let filesystem = dist.join("filesystem");
    assert_eq!(
        printed.lines().collect::<Vec<_>>(),
        [
            filesystem.display().to_string(),
            dist.join("tack-exec").display().to_string()
        ]
    );

    let home = scratch.0.join("home");
    let work = scratch.0.join("work");
    let other = scratch.0.join("other");
    for folder in [&home, &work, &other] {
        fs::create_dir_all(folder).expect("folder");
    }
    let run = |args: &[&str]| {
        output(
            Command::new(&filesystem)
                .args(args)
                .env("HOME", &home)
                .env_remove("XDG_CONFIG_HOME")
                .env("PATH", "/usr/bin:/bin"),
        )
        .expect("run filesystem")
    };

    let granted = run(&["grant", "--write", work.to_str().expect("utf-8")]);
    assert!(granted.status.success(), "grant failed: {}", all(&granted));

    let inside = work.join("a.md");
    let wrote = run(&[
        "write-file",
        "--path",
        inside.to_str().expect("utf-8"),
        "--content",
        "hi",
    ]);
    assert!(wrote.status.success(), "write failed: {}", all(&wrote));
    assert_eq!(fs::read_to_string(&inside).expect("written"), "hi");

    let outside = other.join("a.md");
    let refused = run(&[
        "write-file",
        "--path",
        outside.to_str().expect("utf-8"),
        "--content",
        "hi",
    ]);
    assert!(!refused.status.success(), "write outside succeeded");
    assert!(
        all(&refused).contains("fs_denied"),
        "no fs_denied: {}",
        all(&refused)
    );
    assert!(!outside.exists(), "the refused file exists");
}

#[test]
fn without_tack_exec_the_build_fails_by_name_and_writes_nothing() {
    let scratch = Scratch::new("no-exec");
    let dist = scratch.0.join("dist");

    let out = output(
        Command::new(scratch.lone_tack())
            .arg("build")
            .arg(fixture())
            .args(["--target", "mcp", "--out"])
            .arg(&dist)
            .env("PATH", "/usr/bin:/bin"),
    )
    .expect("run tack build");

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(
        all(&out).contains("tack_exec_missing:tack-exec is not beside"),
        "{}",
        all(&out)
    );
    assert!(!dist.exists());
}

#[test]
fn a_folder_without_cargo_toml_is_refused_by_name() {
    let scratch = Scratch::new("not-rust");
    let tack = scratch.lone_tack();
    fs::write(scratch.0.join("bin/tack-exec"), "").expect("tack-exec stand-in");
    let dist = scratch.0.join("dist");

    let out = output(
        Command::new(tack)
            .arg("build")
            .arg(scratch.0.join("bin"))
            .args(["--target", "mcp", "--out"])
            .arg(&dist)
            .env("PATH", "/usr/bin:/bin"),
    )
    .expect("run tack build");

    assert_eq!(out.status.code(), Some(1), "{}", all(&out));
    assert!(all(&out).contains("not_a_rust_plugin:"), "{}", all(&out));
    assert!(!dist.exists());
}
