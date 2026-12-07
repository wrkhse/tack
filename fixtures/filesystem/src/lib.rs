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
            tool!(read_text_file)
                .describe("Read a file as UTF-8 text; head or tail keep its first or last lines")
                .needs([FsRead]),
            tool!(list_directory)
                .describe("List a folder: one [DIR] or [FILE] line per entry")
                .needs([FsRead]),
            tool!(search_files)
                .describe("Find paths under a folder whose relative path matches a glob")
                .needs([FsRead]),
            tool!(write_file)
                .describe("Create a file, or overwrite one")
                .needs([FsWrite]),
            tool!(edit_file)
                .describe("Replace text in a file, edit by edit, and show the diff")
                .needs([FsWrite]),
            tool!(create_directory)
                .describe("Create a folder and any missing parents")
                .needs([FsWrite]),
        ])
        .register(sandbox())
}
