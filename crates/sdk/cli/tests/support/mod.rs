//! Isolations for in-process CLI tests: each starts `/bin/sh -c <script>` as
//! the worker, or refuses by name.

#![allow(dead_code, reason = "each test binary uses part of this module")]

use std::path::Path;
use std::process::Command;

use tack_plugin::{Isolation, IsolationError};
use tack_plugin_grants::Grants;

/// A worker that is a shell script, so a test controls its reply.
pub struct Script(pub &'static str);

impl Isolation for Script {
    fn command(&self, _: &Grants, _: &Path, _: &[&str]) -> Result<Command, IsolationError> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", self.0]);
        Ok(command)
    }
}

/// An isolation that cannot start a worker.
pub struct Refuse;

impl Isolation for Refuse {
    fn command(&self, _: &Grants, _: &Path, _: &[&str]) -> Result<Command, IsolationError> {
        Err(IsolationError::new("tack_exec_missing", "not here"))
    }
}
