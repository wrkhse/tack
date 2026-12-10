//! `--target mcp`: a Rust plugin built into one binary, its definition
//! checked, with `tack-exec` beside it so the plugin's sandbox finds it.

use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tack_sandbox::TACK_EXEC;

use crate::BuildError;

/// How long `cargo build --release` may run.
pub const CARGO_DEADLINE: Duration = Duration::from_mins(30);

/// The most cargo JSON messages read, in bytes.
pub const MAX_CARGO_OUTPUT: u64 = 64 * 1024 * 1024;

/// How long the built plugin may take to check its definition.
pub const CHECK_DEADLINE: Duration = Duration::from_secs(30);

/// The most of the check's output kept to explain a failure, in bytes.
pub const MAX_CHECK_OUTPUT: u64 = 64 * 1024;

/// The flag that makes a tack plugin check its definition and exit.
const CHECK_FLAG: &str = "--tack-check";

/// Builds the Rust package in `plugin_dir`, checks its definition, and
/// copies its one binary and `exec` into `out`. Returns both paths.
///
/// The build is `cargo build --release`. The check runs the binary with
/// `--tack-check`, and each hook a harness lacks is a warning on standard
/// error.
///
/// # Errors
///
/// [`BuildError::NotRustPlugin`] without a `Cargo.toml`, [`BuildError::Cargo`]
/// when the build fails or passes its deadline, [`BuildError::PluginBinaries`]
/// unless the package has exactly one binary, [`BuildError::Definition`] when
/// the check fails, and [`BuildError::Copy`] naming a copy that fails.
pub fn build_mcp(
    plugin_dir: &Path,
    out: &Path,
    exec: &Path,
    cargo: &OsStr,
) -> Result<Vec<PathBuf>, BuildError> {
    let manifest = plugin_dir.join("Cargo.toml");

    if !manifest.is_file() {
        return Err(BuildError::NotRustPlugin(plugin_dir.to_path_buf()));
    }

    let manifest = std::fs::canonicalize(&manifest).map_err(BuildError::Io)?;
    let messages = cargo_build(cargo, &manifest)?;
    let binaries = binaries(&messages, &manifest);
    let [binary] = binaries.as_slice() else {
        return Err(BuildError::PluginBinaries(binaries.len()));
    };
    let name = binary.file_name().ok_or(BuildError::PluginBinaries(0))?;

    check_and_warn(binary)?;
    std::fs::create_dir_all(out).map_err(BuildError::Io)?;

    let plugin = out.join(name);
    let beside = out.join(TACK_EXEC);
    copy(binary, &plugin)?;
    copy(exec, &beside)?;

    Ok(vec![plugin, beside])
}

/// Copies beside `to`, then renames over it: macOS kills a signed binary
/// whose file was rewritten in place, so a rebuild replaces the file.
fn copy(from: &Path, to: &Path) -> Result<(), BuildError> {
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let staged = to.with_file_name(format!(".{name}.tmp"));
    let failed = |source| BuildError::Copy {
        from: from.to_path_buf(),
        to: to.to_path_buf(),
        source,
    };
    std::fs::copy(from, &staged).map_err(failed)?;
    std::fs::rename(&staged, to).map_err(|source| {
        let _ = std::fs::remove_file(&staged);
        failed(source)
    })
}

/// Runs cargo and returns its JSON messages, read up to `MAX_CARGO_OUTPUT`.
fn cargo_build(cargo: &OsStr, manifest: &Path) -> Result<String, BuildError> {
    let mut command = Command::new(cargo);
    command
        .args([
            "build",
            "--release",
            "--bins",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--manifest-path")
        .arg(manifest)
        .stderr(Stdio::inherit());
    let (status, stdout) = bounded(command, CARGO_DEADLINE, MAX_CARGO_OUTPUT)
        .map_err(|why| BuildError::Cargo(format!("cargo build {why}")))?;

    if !status.success() {
        return Err(BuildError::Cargo(format!("cargo build {status}")));
    }

    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

/// `check_definition`, with a warning on standard error for each hook a
/// harness lacks.
fn check_and_warn(binary: &Path) -> Result<(), BuildError> {
    for missing in check_definition(binary)? {
        eprintln!("warning: {missing}");
    }
    Ok(())
}

/// Runs `binary --tack-check`: a definition the SDK refuses fails here, by
/// the plugin's name, before anything is copied. A passing check gives one
/// line per hook a harness lacks.
fn check_definition(binary: &Path) -> Result<Vec<String>, BuildError> {
    let mut command = Command::new(binary);
    command.arg(CHECK_FLAG).stderr(Stdio::piped());
    let failed = |reason: String| BuildError::Definition(reason.trim().to_owned());
    let (status, output) = bounded(command, CHECK_DEADLINE, MAX_CHECK_OUTPUT).map_err(failed)?;

    if status.success() {
        let output = String::from_utf8_lossy(&output);
        let missing = output
            .lines()
            .filter_map(|line| line.strip_prefix("missing-hook "));
        return Ok(missing.map(str::to_owned).collect());
    }

    let output = String::from_utf8_lossy(&output);
    let output = output.trim();
    let reason = output.strip_prefix("Error: ").unwrap_or(output);
    Err(failed(format!("{reason} ({status})")))
}

/// Runs `command` with no input, reading its piped output up to `cap`
/// bytes and killing it at `deadline`. Standard error is read too when the
/// caller pipes it.
fn bounded(
    mut command: Command,
    deadline: Duration,
    cap: u64,
) -> Result<(ExitStatus, Vec<u8>), String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let readers = [
        child.stdout.take().map(|out| read_capped(out, cap)),
        child.stderr.take().map(|err| read_capped(err, cap)),
    ];
    let status = wait_until(&mut child, Instant::now(), deadline)?;
    let mut output = Vec::new();
    for reader in readers.into_iter().flatten() {
        output.extend(reader.join().map_err(|_| "its output reader failed")?);
    }

    Ok((status, output))
}

fn read_capped(stream: impl Read + Send + 'static, cap: u64) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut stream = stream;
        // Bytes past the cap are drained, so the child never blocks on a full pipe.
        let _ = stream.by_ref().take(cap).read_to_end(&mut kept);
        let _ = std::io::copy(&mut stream, &mut std::io::sink());
        kept
    })
}

fn wait_until(
    child: &mut Child,
    started: Instant,
    deadline: Duration,
) -> Result<ExitStatus, String> {
    loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }

        if started.elapsed() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("passed its deadline and was stopped".to_owned());
        }

        thread::sleep(Duration::from_millis(50));
    }
}

/// The executables cargo reported for the package at `manifest`.
fn binaries(messages: &str, manifest: &Path) -> Vec<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| field(message, "reason") == Some("compiler-artifact"))
        .filter(|message| {
            field(message, "manifest_path")
                .map(|path| std::fs::canonicalize(path).unwrap_or_else(|_| path.into()))
                .as_deref()
                == Some(manifest)
        })
        .filter_map(|message| field(&message, "executable").map(PathBuf::from))
        .collect()
}

fn field<'a>(message: &'a Value, name: &str) -> Option<&'a str> {
    message.get(name).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS kills a signed binary rewritten in place, so a rebuild must
    /// replace the file: the copy lands under a new inode.
    #[test]
    fn a_copy_replaces_the_destination_file() {
        use std::os::unix::fs::MetadataExt;

        let dir = std::env::temp_dir().join(format!("tack-copy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch folder");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::write(&from, "new").expect("source");
        std::fs::write(&to, "old").expect("destination");
        let before = std::fs::metadata(&to).expect("destination").ino();

        let copied = copy(&from, &to);

        let after = std::fs::metadata(&to).expect("destination");
        let text = std::fs::read_to_string(&to).expect("destination");
        std::fs::remove_dir_all(&dir).expect("clean up");
        assert!(copied.is_ok());
        assert_ne!(after.ino(), before);
        assert_eq!(text, "new");
        assert!(!dir.join(".to.tmp").exists());
    }

    #[test]
    fn binaries_keeps_only_this_packages_executables() {
        let messages = [
            r#"{"reason":"compiler-artifact","manifest_path":"/p/Cargo.toml","executable":"/t/p"}"#,
            r#"{"reason":"compiler-artifact","manifest_path":"/p/Cargo.toml","executable":null}"#,
            r#"{"reason":"compiler-artifact","manifest_path":"/q/Cargo.toml","executable":"/t/q"}"#,
            r#"{"reason":"build-finished","manifest_path":"/p/Cargo.toml","executable":"/t/x"}"#,
            "not json",
        ]
        .join("\n");

        assert_eq!(
            binaries(&messages, Path::new("/p/Cargo.toml")),
            vec![PathBuf::from("/t/p")]
        );
    }

    fn sh(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_run_past_its_deadline_is_stopped() {
        let started = Instant::now();

        let ran = bounded(sh("sleep 30"), Duration::from_millis(200), 10);

        assert_eq!(ran, Err("passed its deadline and was stopped".to_owned()));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn output_past_the_cap_is_drained_not_kept() {
        let ran = bounded(sh("head -c 100000 /dev/zero"), Duration::from_secs(30), 10);

        assert_eq!(
            ran.map(|(status, out)| (status.success(), out.len())),
            Ok((true, 10))
        );
    }

    #[test]
    fn the_caps_keep_64_mib_of_cargo_and_64_kib_of_the_check() {
        for (cap, size) in [(MAX_CARGO_OUTPUT, 64 << 20), (MAX_CHECK_OUTPUT, 64 << 10)] {
            let script = format!("head -c {} /dev/zero", size + 1);

            let ran = bounded(sh(&script), Duration::from_secs(30), cap);

            assert_eq!(ran.map(|(_, out)| out.len()), Ok(size));
        }
    }
}
