//! `--target mcp`: a Rust plugin built into one binary, with `tack-exec`
//! beside it so the plugin's sandbox finds it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::BuildError;

/// The binary that applies a plugin's sandbox, found beside `tack`.
pub const TACK_EXEC: &str = "tack-exec";

/// `tack-exec` beside `tack`, else the first in an absolute `PATH` folder.
///
/// # Errors
///
/// [`BuildError::TackExecMissing`] naming where it looked.
pub fn locate_exec(tack: &Path, path: Option<&OsStr>) -> Result<PathBuf, BuildError> {
    let beside = tack.parent().map(|folder| folder.join(TACK_EXEC));
    let on_path = path
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(TACK_EXEC));

    beside
        .into_iter()
        .chain(on_path)
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| BuildError::TackExecMissing(tack.to_path_buf()))
}

/// Builds the Rust package in `plugin_dir` with `cargo build --release` and
/// copies its one binary and `exec` into `out`. Returns both paths.
///
/// # Errors
///
/// [`BuildError::NotRustPlugin`] without a `Cargo.toml`, [`BuildError::Cargo`]
/// when the build fails, [`BuildError::PluginBinaries`] unless the package has
/// exactly one binary, and [`BuildError::Io`] when a copy fails.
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
    let built = Command::new(cargo)
        .args([
            "build",
            "--release",
            "--bins",
            "--message-format=json-render-diagnostics",
        ])
        .arg("--manifest-path")
        .arg(&manifest)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(BuildError::Io)?;

    if !built.status.success() {
        return Err(BuildError::Cargo(built.status.to_string()));
    }

    let binaries = binaries(&String::from_utf8_lossy(&built.stdout), &manifest);
    let [binary] = binaries.as_slice() else {
        return Err(BuildError::PluginBinaries(binaries.len()));
    };
    let name = binary.file_name().ok_or(BuildError::PluginBinaries(0))?;

    std::fs::create_dir_all(out).map_err(BuildError::Io)?;

    let plugin = out.join(name);
    let beside = out.join(TACK_EXEC);
    std::fs::copy(binary, &plugin).map_err(BuildError::Io)?;
    std::fs::copy(exec, &beside).map_err(BuildError::Io)?;

    Ok(vec![plugin, beside])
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
}
