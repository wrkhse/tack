use std::fmt;
use std::path::Path;
use std::process::Command;

use tack_plugin_grants::Grants;

/// Where a plugin's tool code runs: a worker process the operating system
/// confines to the grants. A plugin registers one with `.register(sandbox())`.
pub trait Isolation: Send + Sync {
    /// The command that starts `worker args` confined to `grants`.
    ///
    /// # Errors
    ///
    /// An `IsolationError` naming why the worker cannot be started.
    fn command(
        &self,
        grants: &Grants,
        worker: &Path,
        args: &[&str],
    ) -> Result<Command, IsolationError>;
}

/// Why a worker's command could not be built: a code and a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IsolationError {
    code: &'static str,
    message: String,
}

impl IsolationError {
    /// An error named `code`, explained by `message`.
    #[must_use]
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    /// The machine-readable name of the error.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.code
    }
}

impl fmt::Display for IsolationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code, self.message)
    }
}

impl std::error::Error for IsolationError {}
