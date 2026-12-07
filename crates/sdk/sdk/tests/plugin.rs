//! A plugin definition is checked before it is served.

use incur::Schema;
use serde::Deserialize;
use tack_core::{Content, Deny, Need};
use tack_plugin::{BuildError, Cx, plugin, tool};

#[derive(Deserialize, Schema)]
struct Noop {}

async fn write_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

async fn read_text_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

#[test]
fn duplicate_tool_fails_the_build_by_name() {
    let result = plugin("filesystem")
        .tools([
            tool!(read_text_file),
            tool!(write_file).needs([Need::FsWrite]),
            tool!(write_file).needs([Need::FsWrite]),
        ])
        .into_tools();

    let Err(error) = result else {
        panic!("a duplicate tool must not build");
    };
    assert_eq!(error, BuildError::DuplicateTool("write_file"));
    assert_eq!(error.to_string(), "duplicate tool `write_file`");
}

#[test]
fn a_plugin_carries_its_name_version_and_description() {
    let bare = plugin("filesystem");
    let full = plugin("filesystem")
        .version("1.2.3")
        .describe("File tools confined to granted folders");

    assert_eq!(
        (bare.name(), bare.version_number(), bare.description()),
        ("filesystem", None, None)
    );
    assert_eq!(
        (full.name(), full.version_number(), full.description()),
        (
            "filesystem",
            Some("1.2.3"),
            Some("File tools confined to granted folders")
        )
    );
}

#[test]
fn distinct_tools_build_with_their_needs() {
    let tools = plugin("filesystem")
        .tools([
            tool!(read_text_file).needs([Need::FsRead]),
            tool!(write_file).needs([Need::FsWrite]),
        ])
        .into_tools();

    let Ok(tools) = tools else {
        panic!("distinct tools must build");
    };
    let names: Vec<_> = tools
        .iter()
        .map(|t| (t.command_name(), t.required().to_vec()))
        .collect();
    assert_eq!(
        names,
        [
            ("read-text-file".to_owned(), vec![Need::FsRead]),
            ("write-file".to_owned(), vec![Need::FsWrite]),
        ]
    );
}
