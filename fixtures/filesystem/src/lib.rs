//! The proof plugin: file tools confined to granted folders, with the
//! arguments of Anthropic's reference filesystem MCP server.

mod edit;
mod read;
mod search;
mod write;

use tack::Need::{FsRead, FsWrite};
use tack::sandbox::sandbox;
use tack::{Plugin, plugin, tool};

use edit::edit_file;
use read::{list_directory, read_text_file};
use search::search_files;
use write::{create_directory, write_file};

/// The filesystem plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("filesystem")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("File tools confined to granted folders")
        .tools([
            tool!(read_text_file).needs([FsRead]),
            tool!(list_directory).needs([FsRead]),
            tool!(search_files).needs([FsRead]),
            tool!(write_file).needs([FsWrite]),
            tool!(edit_file).needs([FsWrite]),
            tool!(create_directory).needs([FsWrite]),
        ])
        .register(sandbox())
}
