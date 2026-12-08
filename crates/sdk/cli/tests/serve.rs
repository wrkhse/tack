//! `serve` checks the definition before it reads any argument.

use incur::Schema;
use serde::Deserialize;
use tack_core::{Content, Deny};
use tack_plugin::{BuildError, Cx, handler, plugin, tool};
use tack_plugin_cli::ServeError;

#[derive(Deserialize, Schema)]
struct Noop {}

/// Create a file, or overwrite one
#[handler]
async fn write_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

#[test]
fn serve_refuses_a_duplicate_tool_by_name() {
    let result = tack_plugin_cli::serve(plugin("p").tools([tool!(write_file), tool!(write_file)]));

    assert_eq!(
        result,
        Err(ServeError::Build(BuildError::DuplicateTool {
            plugin: "p",
            tool: "write_file"
        }))
    );
}

#[test]
fn serve_refuses_a_plugin_without_a_sandbox_by_name() {
    let result = tack_plugin_cli::serve(plugin("p").tools([tool!(write_file)]));

    assert_eq!(
        result,
        Err(ServeError::Build(BuildError::MissingSandbox {
            plugin: "p"
        }))
    );
}
