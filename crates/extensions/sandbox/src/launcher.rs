//! Starts a worker under `tack-exec`.

use std::error::Error;
use std::ffi::OsStr;
use std::fmt::{Display, Formatter};
use std::path::PathBuf;
use std::process::Command;

use crate::{Policy, PolicyError};

/// Builds the command that runs a worker inside its sandbox.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Launcher {
    exec: PathBuf,
}

impl Launcher {
    /// A launcher that starts workers through the `tack-exec` binary at
    /// `exec`.
    #[must_use]
    pub fn new(exec: impl Into<PathBuf>) -> Self {
        Self { exec: exec.into() }
    }

    /// The command `tack-exec <policy> <executable> <args>`.
    ///
    /// The policy is checked here, so a bad grant fails in the caller by
    /// name, and `tack-exec` builds it again after the caller hands it over.
    /// The policy travels as an argument: `tack-exec` replaces itself with
    /// the worker, so the worker never sees it.
    ///
    /// # Errors
    ///
    /// Returns the policy error when a grant is refused, and an encode error
    /// when a path is not UTF-8.
    pub fn command<I, S>(&self, policy: &Policy, args: I) -> Result<Command, LaunchError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        policy.to_capability_set()?;
        let json = serde_json::to_string(policy).map_err(LaunchError::Encode)?;
        let mut command = Command::new(&self.exec);
        command.arg(json).arg(&policy.executable).args(args);

        Ok(command)
    }
}

/// Why a worker's command could not be built.
#[derive(Debug)]
#[non_exhaustive]
pub enum LaunchError {
    /// The policy names a grant the sandbox refuses.
    Policy(PolicyError),
    /// The policy cannot be encoded, such as a path that is not UTF-8.
    Encode(serde_json::Error),
}

impl From<PolicyError> for LaunchError {
    fn from(error: PolicyError) -> Self {
        Self::Policy(error)
    }
}

impl Display for LaunchError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Policy(error) => write!(f, "building the sandbox policy: {error}"),
            Self::Encode(error) => write!(f, "encoding the sandbox policy: {error}"),
        }
    }
}

impl Error for LaunchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Policy(error) => Some(error),
            Self::Encode(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::*;
    use crate::{Grants, Network};

    #[test]
    fn the_command_carries_the_policy_then_the_worker_and_its_args() {
        let policy = Policy {
            grants: Grants::default(),
            network: Network::Blocked,
            executable: PathBuf::from("/bin/sh"),
        };
        let command = Launcher::new("/opt/tack-exec").command(&policy, ["-c", "true"]);
        let parts = command.ok().map(|command| {
            let args: Vec<OsString> = command.get_args().map(OsStr::to_os_string).collect();

            (command.get_program().to_os_string(), args)
        });
        let json = serde_json::to_string(&policy).ok();

        assert_eq!(
            parts,
            json.map(|json| (
                OsString::from("/opt/tack-exec"),
                vec![json.into(), "/bin/sh".into(), "-c".into(), "true".into()],
            ))
        );
    }

    #[test]
    fn a_refused_grant_fails_before_any_command() {
        let policy = Policy {
            grants: Grants {
                read: vec![PathBuf::from("relative")],
                write: Vec::new(),
            },
            network: Network::Blocked,
            executable: PathBuf::from("/bin/sh"),
        };
        let error = Launcher::new(Path::new("/opt/tack-exec"))
            .command(&policy, [""; 0])
            .err()
            .map(|error| error.to_string());

        assert_eq!(
            error.as_deref(),
            Some("building the sandbox policy: grant path is relative: relative")
        );
        assert!(
            Launcher::new("/opt/tack-exec")
                .command(&policy, [""; 0])
                .err()
                .and_then(|error| error.source().map(ToString::to_string))
                .is_some_and(|source| source == "grant path is relative: relative")
        );
    }
}
