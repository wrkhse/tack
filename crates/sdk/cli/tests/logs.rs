//! Each tool call leaves a span, and `logs` lists them.

#![cfg(test)]

mod support;

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;
use incur::Schema;
use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{Content, Deny};
use tack_plugin::{Cx, Plugin, handler, plugin, tool};
use tack_plugin_grants::GrantsFile;
use tack_plugin_telemetry::{SpanLog, Trace, file};

use support::Script;

struct Lines(VecDeque<String>);

impl Stream for Lines {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

#[derive(Deserialize, Schema)]
struct Say {
    #[serde(rename = "text")]
    _text: String,
}

/// Says it
#[handler]
async fn say(_: Say, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text(""))
}

struct State(PathBuf);

impl State {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tack-cli-logs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Self(dir)
    }

    /// Runs `p <args> --json` with a worker that runs `script`.
    fn run(&self, script: &'static str, args: &[&str]) -> Value {
        self.serve(script, args, &[])
    }

    /// As `run`, with `lines` on standard input.
    fn serve(&self, script: &'static str, args: &[&str], lines: &[Value]) -> Value {
        let p = plugin("p").tools([tool!(say)]).register(Script(script));
        self.serve_plugin(p, args, lines)
    }

    fn serve_plugin(&self, plugin: Plugin, args: &[&str], lines: &[Value]) -> Value {
        let file = GrantsFile::locate("p", |key| {
            (key == "HOME").then(|| "/nonexistent/tack-logs-test".into())
        })
        .expect("an absolute home");
        let cli = tack_plugin_cli::cli(plugin, &file, SpanLog::new(Some(self.0.clone())))
            .expect("a valid plugin");
        let mut line: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        line.push("--json".to_owned());
        let mut stdin = Lines(lines.iter().map(Value::to_string).collect());
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let mut io = incur::Io {
            env: &|_| None,
            stderr: &mut stderr,
            stdin: &mut stdin,
            stdout: &mut stdout,
            tty: false,
        };
        cli.serve_with(&line, &mut io);
        serde_json::from_slice(&stdout).unwrap_or(Value::Null)
    }
}

impl Drop for State {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn telemetry_lists_the_sinks_the_plugin_chose() {
    let state = State::new("sinks");
    let p = || {
        plugin("p")
            .tools([tool!(say)])
            .register(Script(REPLIES))
            .telemetry([file("/own.jsonl")])
    };

    assert_eq!(
        state.serve_plugin(p(), &["telemetry"], &[]),
        json!([{"sink": "file /own.jsonl", "chosen_by": "plugin", "state": "ok"}])
    );
}

const REPLIES: &str = r#"read request; printf '{"ok":{"text":"secret-result"}}\n'"#;
const REFUSES: &str =
    r#"read request; printf '{"err":{"code":"fs_denied","message":"fs_denied /secret"}}\n'"#;

#[test]
fn logs_lists_each_call_with_its_outcome_and_none_of_its_content() {
    let state = State::new("calls");
    state.run(REPLIES, &["say", "--text", "secret-argument"]);
    state.run(REFUSES, &["say", "--text", "secret-argument"]);

    let all = state.run(REPLIES, &["logs"]);
    let last = state.run(REPLIES, &["logs", "--limit", "1"]);

    let of = |rows: &Value| -> Vec<(Value, Value)> {
        rows.as_array()
            .expect("rows")
            .iter()
            .map(|row| (row["ran"].clone(), row["outcome"].clone()))
            .collect()
    };
    assert_eq!(
        of(&all),
        [
            (json!("say"), json!("ok")),
            (json!("say"), json!("fs_denied"))
        ]
    );
    assert_eq!(of(&last), [(json!("say"), json!("fs_denied"))]);
    let kept = fs::read_to_string(state.0.join("spans.jsonl")).expect("spans");
    assert!(!kept.contains("secret"), "{kept}");
}

#[test]
fn logs_lists_one_trace_when_asked() {
    let state = State::new("trace");
    state.run(REPLIES, &["say", "--text", "a"]);
    state.run(REFUSES, &["say", "--text", "a"]);
    let all = state.run(REPLIES, &["logs"]);
    let trace = all[1]["trace"].as_str().expect("a trace");

    let one = state.run(REPLIES, &["logs", "--trace", trace]);

    assert_eq!(one, json!([all[1]]));
}

#[test]
fn a_tool_call_joins_the_trace_of_the_harness_s_call() {
    let state = State::new("joined");
    let call = |id: u8, meta: Value| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
            "name": "say", "arguments": {"text": "a"}, "_meta": meta,
        }})
    };
    let harness = json!({"tack/call": {"harness": "pi", "session": "s1", "id": "c1"}});
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        call(2, harness),
        call(3, json!({})),
    ];

    state.serve(REPLIES, &["--mcp"], &requests);

    let joined = Trace::of_call("pi", "s1", "c1").id().to_string();
    let rows = state.run(REPLIES, &["logs"]);
    let rows = rows.as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{rows:?}");
    let in_trace: Vec<&Value> = rows.iter().filter(|row| row["trace"] == joined).collect();
    assert_eq!(in_trace.len(), 1, "{rows:?}");
    assert_eq!(in_trace[0]["harness"], "pi");
}

#[test]
fn logs_of_a_plugin_that_never_ran_is_empty() {
    assert_eq!(State::new("none").run(REPLIES, &["logs"]), json!([]));
}
