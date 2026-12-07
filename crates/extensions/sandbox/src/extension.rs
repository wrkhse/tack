//! `sandbox()`: the isolation a plugin registers so each call runs in a
//! worker under `tack-exec`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use tack_plugin::{Isolation, IsolationError};
use tack_plugin_grants::Grants as Granted;

use crate::{Grants, Launcher, Network, Policy};

/// The name of the binary that applies the sandbox.
pub const TACK_EXEC: &str = "tack-exec";

/// The sandbox a plugin registers: `.register(sandbox())`.
#[must_use]
pub const fn sandbox() -> Sandbox {
    Sandbox { _private: () }
}

/// Runs each worker under `tack-exec` with a policy built from the grants:
/// the granted folders, no network, and the worker binary itself.
#[derive(Clone, Copy, Debug)]
pub struct Sandbox {
    _private: (),
}

impl Isolation for Sandbox {
    fn command(
        &self,
        grants: &Granted,
        worker: &Path,
        args: &[&str],
    ) -> Result<Command, IsolationError> {
        let exec = locate(worker, std::env::var_os("PATH").as_deref())?;
        let policy = Policy {
            grants: Grants {
                read: grants.read().iter().cloned().collect(),
                write: grants.write().iter().cloned().collect(),
            },
            network: Network::Blocked,
            executable: worker.to_path_buf(),
        };

        Launcher::new(exec)
            .command(&policy, args)
            .map_err(|error| IsolationError::new("sandbox_policy", error.to_string()))
    }
}

/// `tack-exec` beside `worker`, else the first on `path` (a `PATH` value).
///
/// # Errors
///
/// `tack_exec_missing` naming where it looked.
pub fn locate(worker: &Path, path: Option<&OsStr>) -> Result<PathBuf, IsolationError> {
    let beside = worker.parent().map(|folder| folder.join(TACK_EXEC));
    let on_path = path
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(TACK_EXEC));

    beside
        .into_iter()
        .chain(on_path)
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            IsolationError::new(
                "tack_exec_missing",
                format!("{TACK_EXEC} is not beside {} or on PATH", worker.display()),
            )
        })
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;

    use super::*;

    fn scratch(name: &str) -> Option<PathBuf> {
        let dir = env::temp_dir()
            .canonicalize()
            .ok()?
            .join(format!("tack-locate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).ok()?;
        fs::create_dir_all(dir.join("path")).ok()?;
        Some(dir)
    }

    #[test]
    fn tack_exec_beside_the_worker_wins_over_path() {
        let Some(dir) = scratch("beside") else { return };
        let (bin, path) = (dir.join("bin"), dir.join("path"));
        for folder in [&bin, &path] {
            assert!(fs::write(folder.join(TACK_EXEC), "").is_ok());
        }

        let found = locate(&bin.join("filesystem"), Some(path.as_os_str()));

        assert_eq!(found, Ok(bin.join(TACK_EXEC)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn tack_exec_on_path_is_found_and_relative_entries_are_skipped() {
        let Some(dir) = scratch("path") else { return };
        let path = dir.join("path");
        assert!(fs::write(path.join(TACK_EXEC), "").is_ok());
        let value = env::join_paths(["path".into(), path.clone()]).ok();

        let found = locate(&dir.join("bin/filesystem"), value.as_deref());

        assert_eq!(found, Ok(path.join(TACK_EXEC)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_tack_exec_is_named() {
        let Some(dir) = scratch("missing") else {
            return;
        };
        let worker = dir.join("bin/filesystem");

        let error = locate(&worker, Some(dir.join("path").as_os_str()));

        assert_eq!(
            error.map_err(|error| error.to_string()),
            Err(format!(
                "tack_exec_missing tack-exec is not beside {} or on PATH",
                worker.display()
            ))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_command_runs_the_worker_under_tack_exec_with_the_grants() {
        let Some(dir) = scratch("command") else {
            return;
        };
        let bin = dir.join("bin");
        assert!(fs::write(bin.join(TACK_EXEC), "").is_ok());
        let worker = PathBuf::from("/bin/sh");
        let linked = bin.join("sh");
        let _ = std::os::unix::fs::symlink(&worker, &linked);

        let command = sandbox().command(&Granted::default(), &linked, &["--tack-worker"]);
        let program = command.as_ref().map(|c| c.get_program().to_os_string());
        let last = command
            .as_ref()
            .ok()
            .and_then(|c| c.get_args().last().map(ToOwned::to_owned));

        assert_eq!(program, Ok(bin.join(TACK_EXEC).into_os_string()));
        assert_eq!(last, Some("--tack-worker".into()));
        let _ = fs::remove_dir_all(dir);
    }
}
