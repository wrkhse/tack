//! The built `filesystem` binary serves its tools over stdio MCP with `--mcp`.

#![cfg(test)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;

use common::{Scratch, session};
use serde_json::{Value, json};

fn call_write_file(path: &std::path::Path, content: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "write_file",
        "arguments": {"path": path, "content": content},
    }})
}

#[test]
fn initialize_names_the_server() {
    let scratch = Scratch::new("mcp-init");
    let responses = session(&scratch, &[]);

    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "filesystem");
    assert_eq!(
        responses[0]["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(responses[0]["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn tools_list_has_write_file_with_its_description_and_schema() {
    let scratch = Scratch::new("mcp-list");
    scratch.grant_write();

    let responses = session(
        &scratch,
        &[json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})],
    );

    let tools = responses[1]["result"]["tools"].as_array().expect("tools");
    let tool = tools
        .iter()
        .find(|tool| tool["name"] == "write_file")
        .expect("write_file");
    assert_eq!(tool["description"], "Create a file, or overwrite one");
    let schema = &tool["inputSchema"];
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["required"], json!(["path", "content"]));
    assert_eq!(schema["properties"]["path"]["type"], "string");
    assert_eq!(
        schema["properties"]["path"]["description"],
        "Where to write, inside a granted folder."
    );
    assert_eq!(
        schema["properties"]["content"]["description"],
        "The file's new content."
    );

    let read_only: Vec<_> = tools
        .iter()
        .filter(|tool| tool["annotations"]["readOnlyHint"] == true)
        .map(|tool| tool["name"].clone())
        .collect();
    assert_eq!(
        read_only,
        ["list_directory", "read_text_file", "search_files"],
        "{tools:?}"
    );
    assert_eq!(tool["annotations"]["readOnlyHint"], Value::Null);
}

#[test]
fn tools_call_write_file_writes_the_file() {
    let scratch = Scratch::new("mcp-write");
    scratch.grant_write();
    let target = scratch.0.join("notes.md");

    let responses = session(&scratch, &[call_write_file(&target, "hi")]);

    let result = &responses[1]["result"];
    assert_ne!(result["isError"], true, "result: {result}");
    let text = result["content"][0]["text"].as_str().expect("text content");
    let content: Value = serde_json::from_str(text).expect("the tool's text as JSON");
    assert_eq!(content, json!(format!("wrote {}", target.display())));
    assert_eq!(fs::read_to_string(&target).expect("read back"), "hi");
}

#[test]
fn refused_write_is_an_error_result_carrying_fs_denied() {
    let scratch = Scratch::new("mcp-refused");
    scratch.grant_write();
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o555)).expect("make read-only");
    let target = scratch.0.join("notes.md");

    let responses = session(&scratch, &[call_write_file(&target, "hi")]);

    let result = &responses[1]["result"];
    assert_eq!(result["isError"], true, "result: {result}");
    assert_eq!(
        result["_meta"]["error"]["code"], "fs_denied",
        "result: {result}"
    );
    assert_eq!(
        result["content"][0]["text"],
        format!("fs_denied {}", target.display())
    );
    assert!(!target.exists());
}
