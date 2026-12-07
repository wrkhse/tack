//! The built `filesystem` binary serves its tools over stdio MCP with `--mcp`.

#![cfg(test)]

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

use common::Scratch;
use serde_json::{Value, json};

/// Sends `initialize`, `notifications/initialized` and `requests` (ids from 2),
/// closes stdin, and returns every response by id order.
fn session(requests: &[Value]) -> Vec<Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_filesystem"))
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn filesystem --mcp");
    let mut lines = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    ];
    lines.extend(requests.iter().cloned());
    let mut stdin = child.stdin.take().expect("stdin");
    for line in &lines {
        writeln!(stdin, "{line}").expect("write request");
    }
    drop(stdin);
    let out = child.wait_with_output().expect("wait for filesystem --mcp");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "stdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut responses: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON-RPC line"))
        .collect();
    responses.sort_by_key(|response| response["id"].as_u64());
    let expected = lines.iter().filter(|line| line.get("id").is_some()).count();
    assert_eq!(responses.len(), expected, "stdout: {stdout}");
    responses
}

fn call_write_file(path: &std::path::Path, content: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
        "name": "write-file",
        "arguments": {"path": path, "content": content},
    }})
}

#[test]
fn initialize_names_the_server() {
    let responses = session(&[]);

    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "filesystem");
    assert_eq!(
        responses[0]["result"]["serverInfo"]["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(responses[0]["result"]["capabilities"]["tools"].is_object());
}

#[test]
fn tools_list_has_write_file_with_its_description_and_schema() {
    let responses = session(&[json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})]);

    let tools = responses[1]["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 1, "tools: {tools:?}");
    let tool = &tools[0];
    assert_eq!(tool["name"], "write-file");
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
}

#[test]
fn tools_call_write_file_writes_the_file() {
    let scratch = Scratch::new("mcp-write");
    let target = scratch.0.join("notes.md");

    let responses = session(&[call_write_file(&target, "hi")]);

    let result = &responses[1]["result"];
    assert_ne!(result["isError"], true, "result: {result}");
    let text = result["content"][0]["text"].as_str().expect("text content");
    let content: Value = serde_json::from_str(text).expect("the tool's Content as JSON");
    assert_eq!(
        content,
        json!({"text": format!("wrote {}", target.display())})
    );
    assert_eq!(fs::read_to_string(&target).expect("read back"), "hi");
}

#[test]
fn refused_write_is_an_error_result_carrying_fs_denied() {
    let scratch = Scratch::new("mcp-refused");
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o555)).expect("make read-only");
    let target = scratch.0.join("notes.md");

    let responses = session(&[call_write_file(&target, "hi")]);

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
