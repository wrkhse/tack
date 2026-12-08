//! `sandbox()`: the isolation a plugin registers so each call runs in a
//! worker under `tack-exec`.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use tack_core::{Grants, Isolation, IsolationError};

use crate::{Launcher, Network, Policy};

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
        grants: &Grants,
        worker: &Path,
        args: &[&str],
    ) -> Result<Command, IsolationError> {
        let exec = beside(worker)
            .map_err(|error| IsolationError::new("tack_exec_missing", error.to_string()))?;
        let policy = Policy {
            grants: grants.clone(),
            network: Network::Blocked,
            executable: worker.to_path_buf(),
        };

        Launcher::new(exec)
            .command(&policy, args)
            .map_err(|error| IsolationError::new("sandbox_policy", error.to_string()))
    }
}

/// `tack-exec` in the folder of `binary`: the plugin's own, or `tack`'s
/// when it builds one. `PATH` is never searched, so the program that applies
/// the sandbox is the one installed with the binary.
///
/// # Errors
///
/// `ExecMissing` naming `binary`.
pub fn beside(binary: &Path) -> Result<PathBuf, ExecMissing> {
    binary
        .parent()
        .map(|folder| folder.join(TACK_EXEC))
        .filter(|exec| exec.is_file())
        .ok_or_else(|| ExecMissing {
            binary: binary.to_path_buf(),
        })
}

/// No `tack-exec` beside a binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecMissing {
    /// The binary it should be beside.
    pub binary: PathBuf,
}

impl fmt::Display for ExecMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{TACK_EXEC} is not beside {}", self.binary.display())
    }
}

impl std::error::Error for ExecMissing {}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = env::temp_dir()
            .canonicalize()
            .expect("temp folder")
            .join(format!("tack-locate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("bin")).expect("bin folder");
        dir
    }

    #[test]
    fn tack_exec_beside_the_binary_is_found() {
        let dir = scratch("beside");
        let bin = dir.join("bin");
        fs::write(bin.join(TACK_EXEC), "").expect("tack-exec");

        let found = beside(&bin.join("filesystem"));

        fs::remove_dir_all(dir).expect("clean up");
        assert_eq!(found, Ok(bin.join(TACK_EXEC)));
    }

    #[test]
    fn a_missing_tack_exec_is_named_and_path_is_not_searched() {
        let dir = scratch("missing");
        let worker = dir.join("bin/filesystem");
        let on_path = dir.join("path");
        fs::create_dir_all(&on_path).expect("path folder");
        fs::write(on_path.join(TACK_EXEC), "").expect("tack-exec on PATH");

        let error = sandbox().command(&Grants::default(), &worker, &[]);

        fs::remove_dir_all(dir).expect("clean up");
        assert_eq!(
            error.map(|_| ()).map_err(|error| error.to_string()),
            Err(format!(
                "tack_exec_missing tack-exec is not beside {}",
                worker.display()
            ))
        );
    }

    #[test]
    fn the_command_runs_the_worker_under_tack_exec_with_the_grants() {
        let dir = scratch("command");
        let bin = dir.join("bin");
        fs::write(bin.join(TACK_EXEC), "").expect("tack-exec");
        let linked = bin.join("sh");
        std::os::unix::fs::symlink("/bin/sh", &linked).expect("worker link");

        let command = sandbox().command(&Grants::default(), &linked, &["--tack-worker"]);
        let program = command.as_ref().map(|c| c.get_program().to_os_string());
        let last = command
            .as_ref()
            .ok()
            .and_then(|c| c.get_args().last().map(ToOwned::to_owned));

        fs::remove_dir_all(dir).expect("clean up");
        assert_eq!(program, Ok(bin.join(TACK_EXEC).into_os_string()));
        assert_eq!(last, Some("--tack-worker".into()));
    }
}
