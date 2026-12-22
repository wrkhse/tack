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
use tack_plugin::{Cx, handler, plugin, tool};
use tack_plugin_grants::GrantsFile;
use tack_plugin_telemetry::SpanLog;

use support::Script;

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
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
        let file = GrantsFile::locate("p", |key| {
            (key == "HOME").then(|| "/nonexistent/tack-logs-test".into())
        })
        .expect("an absolute home");
        let cli = tack_plugin_cli::cli(
            plugin("p").tools([tool!(say)]).register(Script(script)),
            &file,
            SpanLog::new(Some(self.0.clone())),
        )
        .expect("a valid plugin");
        let mut line: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        line.push("--json".to_owned());
        let mut stdin = NoInput(VecDeque::new());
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
fn logs_of_a_plugin_that_never_ran_is_empty() {
    assert_eq!(State::new("none").run(REPLIES, &["logs"]), json!([]));
}
