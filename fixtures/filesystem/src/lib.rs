//! The proof plugin: file tools confined to granted folders.

use serde::Deserialize;
use tack::Need::FsWrite;
use tack::sandbox::sandbox;
use tack::{Content, Cx, Deny, Plugin, Schema, plugin, tool};

/// The filesystem plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("filesystem")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("File tools confined to granted folders")
        .tools([tool!(write_file)
            .describe("Create a file, or overwrite one")
            .needs([FsWrite])])
        .register(sandbox())
}

/// The arguments of `write_file`.
#[derive(Deserialize, Schema)]
struct WriteFile {
    /// Where to write, inside a granted folder.
    path: tack::Path,
    /// The file's new content.
    content: String,
}

async fn write_file(args: WriteFile, cx: Cx) -> Result<Content, Deny> {
    cx.fs().write(&args.path, &args.content).await?;

    Ok(Content::text(format!("wrote {}", args.path)))
}
