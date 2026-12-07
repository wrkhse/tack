//! Serves a plugin as an incur CLI: each granted tool is a command, beside
//! `grant`. The CLI is the front; each call runs in a worker, the plugin
//! binary started again through the plugin's isolation.

mod grant;
mod worker;

use std::fmt;
use std::io;

use incur::Cli;
use incur::mcp::{Discovery, Mcp};
use tack_plugin::{BuildError, Built, Plugin};
use tack_plugin_grants::{GrantError, GrantsFile};

pub use worker::{CALL_TIMEOUT, MAX_MESSAGE, MAX_WORKERS, WORKER_FLAG};

/// The plugin as a CLI, with `grant` and its granted tools.
///
/// Each tool whose needs the grants in `file` meet is a command. A call
/// checks its arguments here, then runs in a worker the plugin's isolation
/// confines to the grants. `--mcp` serves the same tools over stdio MCP,
/// each listed by its command name with its full schema; `grant` is not
/// served there, so an agent cannot widen its own grants.
///
/// # Errors
///
/// `ServeError::Build` when the definition is invalid, and
/// `ServeError::Grants` when the grants file is refused.
pub fn cli(plugin: Plugin, file: &GrantsFile) -> Result<Cli, ServeError> {
    let mut cli = Cli::new(plugin.name()).mcp(Mcp::new().discovery(Discovery::Direct));

    if let Some(version) = plugin.version_number() {
        cli = cli.version(version);
    }
    if let Some(description) = plugin.description() {
        cli = cli.description(description);
    }

    let Built { tools, isolation } = plugin.build()?;
    let grants = file.load()?;
    let tools: Vec<_> = tools
        .into_iter()
        .filter(|tool| grants.allows(tool.required()))
        .collect();
    let forward = worker::Front::forward(isolation, grants);

    for tool in tools {
        cli = cli.command(tool.command_name(), tool.into_command(forward.clone()));
    }

    Ok(cli.command("grant", grant::command(file.clone())))
}

/// Runs the plugin with the process arguments, then exits with its code.
///
/// Started with `WORKER_FLAG`, it is a worker: it runs one call from
/// standard input and replies on standard output. Otherwise it is the CLI,
/// with the grants in its config folder.
///
/// # Errors
///
/// The `ServeError`, before anything runs.
pub fn serve(plugin: Plugin) -> Result<(), ServeError> {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == WORKER_FLAG)
    {
        let Built { tools, .. } = plugin.build()?;
        return worker::serve(&tools, io::stdin().lock(), io::stdout().lock())
            .map_err(|error| ServeError::Worker(error.to_string()));
    }

    let file = GrantsFile::locate(plugin.name(), |key| std::env::var_os(key))?;

    cli(plugin, &file)?.serve();
    Ok(())
}

/// Why a plugin could not be served.
#[derive(Clone, PartialEq, Eq)]
pub enum ServeError {
    /// The definition is invalid.
    Build(BuildError),
    /// The grants file was refused.
    Grants(GrantError),
    /// The worker could not reply.
    Worker(String),
}

impl From<BuildError> for ServeError {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

impl From<GrantError> for ServeError {
    fn from(error: GrantError) -> Self {
        Self::Grants(error)
    }
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(error) => error.fmt(f),
            Self::Grants(error) => error.fmt(f),
            Self::Worker(reason) => write!(f, "worker_failed {reason}"),
        }
    }
}

// A plugin's main returns this error, and Rust prints a returned error with
// Debug: show the user the named reason rather than the enum's structure.
impl fmt::Debug for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for ServeError {}
