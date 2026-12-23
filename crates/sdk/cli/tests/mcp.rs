//! `--mcp` lists each tool directly, by its name, with its description.

use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

mod support;

use futures_core::Stream;
use incur::{Io, Schema};
use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{Content, Deny, Need};
use tack_plugin::{Cx, handler, plugin, tool};
use tack_plugin_grants::GrantsFile;

/// Standard input as a fixed list of lines.
struct Lines(VecDeque<String>);

impl Stream for Lines {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

#[derive(Deserialize, Schema)]
struct Noop {}

/// Read a file as UTF-8 text
#[handler]
async fn read_text_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

/// Create a file, or overwrite one
#[handler]
async fn write_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

#[test]
fn tools_list_names_each_granted_tool_with_its_description() {
    // A home that does not exist has no grants file, so nothing is granted.
    let file = GrantsFile::locate("filesystem", |key| {
        (key == "HOME").then(|| "/nonexistent/tack-mcp-test".into())
    })
    .expect("an absolute home");
    let cli = tack_plugin_cli::cli(
        plugin("filesystem")
            .tools([
                tool!(read_text_file),
                tool!(write_file).needs([Need::FsWrite]),
            ])
            .register(support::Refuse),
        &file,
        tack_plugin_telemetry::SpanLog::new(None),
    )
    .expect("a valid plugin");
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ];
    let mut stdin = Lines(requests.iter().map(Value::to_string).collect());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut io = Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };

    let code = cli.serve_with(&["--mcp".to_owned()], &mut io);

    let stdout = String::from_utf8_lossy(&stdout);
    assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&stderr));
    let list: Value = stdout
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a JSON-RPC line"))
        .find(|response| response["id"] == 2)
        .expect("a tools/list response");
    let names: Vec<_> = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| (tool["name"].clone(), tool["description"].clone()))
        .collect();
    let read = (json!("read_text_file"), json!("Read a file as UTF-8 text"));
    assert!(names.contains(&read), "{names:?}");
    let names: Vec<_> = names.iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["friction_log", "read_text_file"]);
}
