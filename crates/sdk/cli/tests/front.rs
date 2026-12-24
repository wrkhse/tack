//! The front sends a call to a worker process and settles on its reply, its
//! exit without one, an unreadable or oversized reply, and an isolation that
//! cannot start it.

#![cfg(test)]

mod support;

use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;
use incur::Schema;
use serde::Deserialize;
use serde_json::Value;
use tack_core::{Content, Deny};
use tack_plugin::{Cx, Isolation, handler, plugin, tool};
use tack_plugin_grants::GrantsFile;
use tack_plugin_telemetry::SpanLog;

use support::{Refuse, Script};

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

#[derive(Deserialize, Schema)]
struct Noop {}

/// Greets
#[handler]
async fn greet(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ran in the front"))
}

/// Calls `greet --json` with the worker `isolation` starts; returns its code
/// and output as JSON.
fn call(isolation: impl Isolation + 'static) -> (i32, Value) {
    let file = GrantsFile::locate("p", |key| {
        (key == "HOME").then(|| "/nonexistent/tack-front-test".into())
    })
    .expect("an absolute home");
    let cli = tack_plugin_cli::cli(
        plugin("p").tools([tool!(greet)]).register(isolation),
        &file,
        SpanLog::new(None),
    )
    .expect("a valid plugin");
    let mut stdin = NoInput(VecDeque::new());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut io = incur::Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };

    let code = cli.serve_with(&["greet".to_owned(), "--json".to_owned()], &mut io);

    let output = String::from_utf8_lossy(&stdout);
    let json = serde_json::from_str(&output)
        .unwrap_or_else(|_| panic!("JSON output: {output}{}", String::from_utf8_lossy(&stderr)));
    (code, json)
}

#[test]
fn the_reply_is_the_result_and_the_handler_does_not_run_in_the_front() {
    let (code, output) = call(Script(
        r#"read request; printf '{"ok":{"text":"ran in the worker"}}\n'"#,
    ));

    assert_eq!(code, 0, "{output}");
    assert_eq!(output, "ran in the worker", "{output}");
}

#[test]
fn the_worker_receives_one_request_line_naming_the_tool_the_project_and_the_time_left() {
    let (code, output) = call(Script(
        r#"read request; printf '{"ok":{"text":"%s"}}\n' "$(printf %s "$request" | tr '"' "'")""#,
    ));

    assert_eq!(code, 0, "{output}");
    let project = env!("CARGO_MANIFEST_DIR");
    let left = output
        .as_str()
        .and_then(|line| {
            line.strip_prefix(&format!(
                "{{'tool':'greet','args':{{}},'project':'{project}','limit_ms':"
            ))
        })
        .and_then(|line| line.strip_suffix('}'))
        .and_then(|left| left.parse::<u64>().ok());
    assert!(
        left.is_some_and(|left| (1..=60_000).contains(&left)),
        "{output}"
    );
}

#[test]
fn a_denied_reply_keeps_its_code() {
    let (code, output) = call(Script(
        r#"read request; printf '{"err":{"code":"fs_denied","message":"fs_denied /x"}}\n'"#,
    ));

    assert_ne!(code, 0, "{output}");
    assert_eq!(output["code"], "fs_denied", "{output}");
    assert_eq!(output["message"], "fs_denied /x", "{output}");
}

#[test]
fn a_worker_that_exits_without_a_reply_is_worker_failed() {
    let (code, output) = call(Script("exit 3"));

    assert_ne!(code, 0, "{output}");
    assert_eq!(output["code"], "worker_failed", "{output}");
    let message = output["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("worker_failed worker exited (")
            && message.ends_with(") without a reply"),
        "{output}"
    );
}

#[test]
fn an_unreadable_reply_is_worker_failed() {
    let (_, output) = call(Script("echo garbage"));

    assert_eq!(output["code"], "worker_failed", "{output}");
    let message = output["message"].as_str().unwrap_or_default();
    assert!(
        message.starts_with("worker_failed unreadable reply: "),
        "{output}"
    );
}

#[test]
fn an_oversized_reply_is_worker_failed() {
    let (_, output) = call(Script("head -c 16777217 /dev/zero"));

    assert_eq!(output["code"], "worker_failed", "{output}");
    assert_eq!(
        output["message"],
        format!(
            "worker_failed reply over {} bytes",
            tack_plugin_cli::MAX_MESSAGE
        ),
        "{output}"
    );
}

#[test]
fn a_reply_of_exactly_the_limit_is_read() {
    // `{"ok":{"text":"…"}}` is 18 bytes around the text, and the newline makes 19.
    let script = r#"read request; printf '{"ok":{"text":"'; head -c 16777197 /dev/zero | tr '\0' a; printf '"}}\n'"#;
    let (code, output) = call(Script(script));

    assert_eq!(code, 0);
    assert_eq!(output.as_str().map(str::len), Some(16_777_197));
}

#[test]
fn an_isolation_that_cannot_start_the_worker_is_named() {
    let (code, output) = call(Refuse);

    assert_ne!(code, 0, "{output}");
    assert_eq!(output["code"], "tack_exec_missing", "{output}");
    assert_eq!(output["message"], "tack_exec_missing not here", "{output}");
}

#[derive(Deserialize, Schema)]
struct Say {
    text: String,
}

/// Says it
#[handler]
async fn say(args: Say, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text(args.text))
}

/// Calls `say` over `--mcp` with `text`, through a worker that replies
/// with the length of the request line it read; returns the call's result.
fn say_over_mcp(text: &str) -> Value {
    let file = GrantsFile::locate("p", |key| {
        (key == "HOME").then(|| "/nonexistent/tack-front-test".into())
    })
    .expect("an absolute home");
    let worker = Script(r#"read -r request; printf '{"ok":{"text":"%s"}}\n' "${#request}""#);
    let cli = tack_plugin_cli::cli(
        plugin("p").tools([tool!(say)]).register(worker),
        &file,
        SpanLog::new(None),
    )
    .expect("a valid plugin");
    let requests = [
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
        serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "say", "arguments": {"text": text}}}),
    ];
    let mut stdin = NoInput(requests.iter().map(Value::to_string).collect());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut io = incur::Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };

    cli.serve_with(&["--mcp".to_owned()], &mut io);

    String::from_utf8_lossy(&stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|response| response["id"] == 2)
        .map_or(Value::Null, |response| response["result"].clone())
}

/// The text that makes the request line, newline included, `len` bytes long,
/// with a time left of five digits: 10 to 60 s.
fn text_for_request_of(len: usize) -> String {
    let project = env!("CARGO_MANIFEST_DIR");
    let empty =
        format!(r#"{{"tool":"say","args":{{"text":""}},"project":"{project}","limit_ms":59999}}"#)
            .len()
            .saturating_add(1);
    "a".repeat(len.saturating_sub(empty))
}

#[test]
fn a_request_of_exactly_the_limit_is_sent() {
    let max = tack_plugin_cli::MAX_MESSAGE;

    let result = say_over_mcp(&text_for_request_of(max));

    assert_ne!(result["isError"], true, "{result}");
    // incur gives a command's output to MCP as JSON: here a string.
    assert_eq!(
        result["content"][0]["text"],
        format!("\"{}\"", max.saturating_sub(1)),
        "{result}"
    );
}

#[test]
fn a_request_over_the_limit_is_worker_failed_without_a_worker() {
    let max = tack_plugin_cli::MAX_MESSAGE;

    let result = say_over_mcp(&text_for_request_of(max.saturating_add(1)));

    assert_eq!(result["isError"], true, "{result}");
    assert_eq!(
        result["_meta"]["error"]["code"], "worker_failed",
        "{result}"
    );
    assert_eq!(
        result["content"][0]["text"],
        format!("worker_failed request over {max} bytes"),
        "{result}"
    );
}
