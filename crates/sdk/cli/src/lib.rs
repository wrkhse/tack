//! Serves a plugin as an incur CLI: each granted tool is a command, beside
//! `grant`.

mod grant;

use std::fmt;

use incur::Cli;
use incur::mcp::{Discovery, Mcp};
use tack_plugin::{BuildError, Plugin};
use tack_plugin_grants::{GrantError, GrantsFile};

/// The plugin as a CLI, with `grant` and its granted tools.
///
/// Each tool whose needs the grants in `file` meet is a command. `--mcp` serves the same tools over stdio MCP,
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

    let tools = plugin.into_tools()?;
    let grants = file.load()?;

    for tool in tools
        .into_iter()
        .filter(|tool| grants.allows(tool.required()))
    {
        cli = cli.command(tool.command_name(), tool.into_command());
    }

    Ok(cli.command("grant", grant::command(file.clone())))
}

/// Runs the plugin's CLI with the process arguments and the grants in its
/// config folder, then exits with its code.
///
/// # Errors
///
/// The `ServeError`, before anything runs.
pub fn serve(plugin: Plugin) -> Result<(), ServeError> {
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
