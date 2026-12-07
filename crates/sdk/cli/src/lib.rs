//! Serves a plugin as an incur CLI: each tool is a command.

use incur::Cli;
use tack_plugin::{BuildError, Plugin};

/// The plugin as a CLI, one command per tool.
///
/// # Errors
///
/// The plugin's `BuildError` when its definition is invalid.
pub fn cli(plugin: Plugin) -> Result<Cli, BuildError> {
    let mut cli = Cli::new(plugin.name());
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
