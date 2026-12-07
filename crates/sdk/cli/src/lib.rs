//! Serves a plugin as an incur CLI: each tool is a command.

use incur::Cli;
use incur::mcp::{Discovery, Mcp};
use tack_plugin::{BuildError, Plugin};

/// The plugin as a CLI, one command per tool. `--mcp` serves the same tools over stdio MCP,
/// each listed by its command name with its full schema.
///
/// # Errors
///
/// The plugin's `BuildError` when its definition is invalid.
pub fn cli(plugin: Plugin) -> Result<Cli, BuildError> {
    let mut cli = Cli::new(plugin.name()).mcp(Mcp::new().discovery(Discovery::Direct));
    if let Some(version) = plugin.version_number() {
        cli = cli.version(version);
    }
    if let Some(description) = plugin.description() {
        cli = cli.description(description);
    }
    for tool in plugin.into_tools()? {
        cli = cli.command(tool.command_name(), tool.into_command());
    }
    Ok(cli)
}

/// Runs the plugin's CLI with the process arguments, then exits with its code.
///
/// # Errors
///
/// The plugin's `BuildError`, before anything runs.
pub fn serve(plugin: Plugin) -> Result<(), BuildError> {
    cli(plugin)?.serve();
    Ok(())
}
