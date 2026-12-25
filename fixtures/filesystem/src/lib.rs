//! The proof plugin: file tools confined to granted folders, with the
//! arguments of Anthropic's reference filesystem MCP server.

mod edit;
mod read;
mod search;
mod write;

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
            tool!(read_text_file),
            tool!(list_directory),
            tool!(search_files),
            tool!(write_file),
            tool!(edit_file),
            tool!(create_directory),
        ])
        .register(sandbox())
}
