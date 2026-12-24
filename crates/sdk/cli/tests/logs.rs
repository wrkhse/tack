//! Each tool call leaves a span, which `logs` lists, and friction, which
//! `friction` does.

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
use tack_plugin_telemetry::{Kind, Outcome, Running, SpanLog, Trace, What, file};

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

    /// Sends `calls` to `p --mcp`.
    fn mcp(&self, script: &'static str, calls: impl IntoIterator<Item = Value>) {
        let mut requests = vec![
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"},
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        ];
        requests.extend(calls);
        self.serve(script, &["--mcp"], &requests);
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

/// A `tools/call` of `say`.
fn call(id: u8, arguments: &Value, meta: &Value) -> Value {
    call_of("say", id, arguments, meta)
}

fn call_of(tool: &str, id: u8, arguments: &Value, meta: &Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
        "name": tool, "arguments": arguments, "_meta": meta,
    }})
}

/// The `_meta` of call `id` in Pi's session `s1`.
fn in_session(id: u8) -> Value {
    json!({"tack/call": {"harness": "pi", "session": "s1", "id": id.to_string()}})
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

/// A worker that sends 33 steps, one more than is kept.
const STEPS: &str = r#"read request; printf '{"err":{"code":"fs_denied","message":"no"},"steps":['
for i in $(seq 32); do printf '{"name":"poll","start_ms":5,"duration_us":7000,"content":"page %s","failed":"exec_failed"},' $i; done
printf '{"name":"extra","start_ms":5,"duration_us":7000}]}\n'"#;

#[test]
fn a_call_s_steps_are_spans_below_it_with_their_content_in_one_trace() {
    let state = State::new("steps");
    state.mcp(STEPS, [call(2, &json!({"text": "a"}), &in_session(2))]);

    let all = state.run(REPLIES, &["logs"]);
    let rows = all.as_array().expect("rows");
    assert_eq!(rows.len(), 33, "{all}");
    assert_eq!(
        (&rows[0]["ran"], &rows[1]["ran"]),
        (&json!("say"), &json!("poll"))
    );
    assert_eq!(
        (&rows[1]["ms"], &rows[1]["outcome"]),
        (&json!(7), &json!("exec_failed"))
    );
    for key in ["trace", "session", "harness"] {
        assert_eq!(rows[1][key], rows[0][key], "{key}");
    }
    assert!(!all.to_string().contains("page"), "{all}");
    assert!(!all.to_string().contains("extra"), "{all}");

    let trace = rows[0]["trace"].as_str().expect("a trace");
    let one = state.run(REPLIES, &["logs", "--trace", trace]);
    assert_eq!(one[0].get("content"), None);
    assert_eq!(one[1]["content"], "page 1");
    let spans = SpanLog::new(Some(state.0.clone()))
        .last(33, |_| true)
        .expect("spans");
    assert_eq!(spans[1].parent_id.as_ref(), Some(&spans[0].span_id));
    let failed = state.run(REPLIES, &["logs", "--outcome", "exec_failed"]);
    assert_eq!(failed.as_array().map(Vec::len), Some(32), "{failed}");
    // The call is a fault; its failed steps are not.
    assert_eq!(state.run(REPLIES, &["friction"])[0]["count"], 1);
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
fn logs_lists_one_session_by_the_harness_s_id_or_the_one_a_row_shows() {
    let state = State::new("session");
    let text = json!({"text": "a"});
    let other = json!({"tack/call": {"harness": "pi", "session": "s2", "id": "9"}});
    state.mcp(REPLIES, [call(2, &text, &in_session(2))]);
    state.mcp(REPLIES, [call(3, &text, &other)]);
    state.mcp(REFUSES, [call(4, &text, &in_session(4))]);
    state.run(REPLIES, &["say", "--text", "a"]);

    let all = state.run(REPLIES, &["logs"]);
    let by_id = state.run(REPLIES, &["logs", "--session", "s1"]);
    let shown = all[0]["session"].as_str().expect("a session");
    let by_shown = state.run(REPLIES, &["logs", "--session", shown]);

    assert_eq!(by_id, json!([all[0], all[2]]));
    assert_eq!(by_shown, by_id);
    assert_ne!(shown, "s1");
    assert_eq!(all[3]["session"], Value::Null);
    let failed = ["logs", "--session", "s1", "--outcome", "fs_denied"];
    assert_eq!(state.run(REPLIES, &failed), json!([all[2]]));
    assert_eq!(state.run(REPLIES, &["logs", "--session", "s3"]), json!([]));
}

#[test]
fn logs_lists_a_hook_s_runs_by_how_they_ended() {
    let state = State::new("hook");
    let log = SpanLog::new(Some(state.0.clone()));
    let ran = |kind, name, outcome| {
        let what = What {
            plugin: "p",
            kind,
            name,
            harness: None,
            tool: None,
        };
        log.append(
            &Running::start(None, what)
                .expect("randomness")
                .finish(outcome),
        );
    };
    ran(Kind::Hook, "ToolBefore", Outcome::Deny);
    ran(Kind::Hook, "ToolBefore", Outcome::Allow);
    ran(Kind::Hook, "ToolAfter", Outcome::Deny);
    ran(Kind::Tool, "ToolBefore", Outcome::Ok);

    let all = state.run(REPLIES, &["logs"]);
    let of = |args: &[&str]| state.run(REPLIES, &[&["logs"], args].concat());

    assert_eq!(of(&["--hook", "ToolBefore"]), json!([all[0], all[1]]));
    assert_eq!(of(&["--outcome", "deny"]), json!([all[0], all[2]]));
    assert_eq!(
        of(&["--hook", "ToolBefore", "--outcome", "deny", "--limit", "1"]),
        json!([all[0]])
    );
    let unknown = of(&["--hook", "toolbefore"]);
    assert_eq!(unknown["code"], "invalid_args", "{unknown}");
}

#[test]
fn a_tool_call_joins_the_trace_of_the_harness_s_call() {
    let state = State::new("joined");
    let call = |id, meta| call(id, &json!({"text": "a"}), &meta);
    let harness = json!({"tack/call": {"harness": "pi", "session": "s1", "id": "c1"}});

    state.mcp(REPLIES, [call(2, harness), call(3, json!({}))]);

    let joined = Trace::of_call("pi", "s1", "c1").id().to_string();
    let rows = state.run(REPLIES, &["logs"]);
    let rows = rows.as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{rows:?}");
    let in_trace: Vec<&Value> = rows.iter().filter(|row| row["trace"] == joined).collect();
    assert_eq!(in_trace.len(), 1, "{rows:?}");
    assert_eq!(in_trace[0]["harness"], "pi");
}

#[test]
fn arguments_the_schema_refuses_leave_a_span_and_friction() {
    let state = State::new("rejected");
    state.mcp(
        REPLIES,
        [call(2, &json!({"txet": "secret"}), &in_session(2))],
    );
    state.run(REPLIES, &["say"]);

    let rows = state.run(REPLIES, &["logs"]);
    let outcomes: Vec<(&Value, &Value)> = rows
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| (&row["outcome"], &row["harness"]))
        .collect();
    let rejected = json!("args_rejected");
    assert_eq!(
        outcomes,
        [(&rejected, &json!("pi")), (&rejected, &Value::Null)]
    );
    let friction = state.run(REPLIES, &["friction"]);
    assert_eq!(friction.as_array().map(Vec::len), Some(1), "{friction}");
    assert_eq!(friction[0]["count"], 2);
    let id = friction[0]["id"].as_str().expect("an id");
    assert!(id.ends_with("-rejected-arguments"), "{id}");
    let kept = fs::read_to_string(state.0.join("spans.jsonl")).expect("spans");
    assert_eq!(
        kept.matches("\"friction\":[\"rejected-arguments\"]")
            .count(),
        2,
        "{kept}"
    );
}

#[test]
fn a_call_repeated_in_a_session_is_friction_and_one_from_the_command_line_is_not() {
    let state = State::new("repeated");
    for _ in 0..6 {
        state.run(REPLIES, &["say", "--text", "secret"]);
    }
    assert_eq!(state.run(REPLIES, &["friction"]), json!([]));

    let same = json!({"text": "secret"});
    for id in 2..6 {
        state.mcp(REPLIES, [call(id, &same, &in_session(id))]);
    }
    assert_eq!(state.run(REPLIES, &["friction"]), json!([]));
    state.mcp(REPLIES, [call(6, &same, &in_session(6))]);

    let friction = state.run(REPLIES, &["friction"]);
    let id = friction[0]["id"].as_str().expect("an id");
    assert!(id.ends_with("-repeated-calls"), "{id}");
    let kept = fs::read_to_string(state.0.join("friction").join(id).join("friction.md"));
    assert!(!kept.expect("friction.md").contains("secret"));
}

#[test]
fn friction_shows_a_fault_until_it_is_removed() {
    let state = State::new("fault");
    state.run(REFUSES, &["say", "--text", "a"]);
    state.run(REFUSES, &["say", "--text", "b"]);

    let listed = state.run(REPLIES, &["friction"]);
    let id = listed[0]["id"].as_str().expect("an id");
    assert_eq!(
        listed,
        json!([{
            "id": id,
            "severity": "major",
            "count": 2,
            "version": null,
            "title": "`say` failed with `fs_denied`",
        }])
    );
    let one = state.run(REPLIES, &["friction", id]);
    let body = one["body"].as_str().expect("a body");
    assert!(body.starts_with("## Expected Behavior"), "{body}");

    let kept = state.run(REPLIES, &["friction", "--remove"]);
    assert_eq!(kept["code"], "invalid_args", "{kept}");
    assert_eq!(state.run(REPLIES, &["friction", id, "--remove"]), json!([]));
    let gone = state.run(REPLIES, &["friction", id]);
    assert_eq!(gone["code"], "unknown_friction", "{gone}");
}

#[test]
fn friction_log_keeps_what_an_agent_noticed_and_its_words_leave_no_span() {
    let state = State::new("noticed");
    let words = json!({
        "title": "no way to say it twice", "expected": "a count", "actual": "once", "tool": "say",
    });
    state.mcp(
        REFUSES,
        [call_of("friction_log", 2, &words, &in_session(2))],
    );
    let again = state.run(
        REFUSES,
        &[
            "friction-log",
            "--title",
            "no way to say it twice",
            "--expected",
            "x",
            "--actual",
            "y",
            "--tool",
            "say",
        ],
    );

    let listed = state.run(REPLIES, &["friction"]);
    let id = listed[0]["id"].as_str().expect("an id");
    assert_eq!(again, json!(format!("kept as {id}")));
    assert_eq!(
        listed,
        json!([{
            "id": id,
            "severity": "minor",
            "count": 2,
            "version": null,
            "title": "no way to say it twice",
        }])
    );
    let one = state.run(REPLIES, &["friction", id]);
    assert_eq!(
        one["body"],
        "## Expected Behavior\n\na count\n\n## Current Behavior\n\nonce"
    );
    let logs = state.run(REPLIES, &["logs"]);
    assert_eq!(logs[0]["ran"], "friction_log");
    assert_eq!(logs[0]["harness"], "pi");
    let kept = fs::read_to_string(state.0.join("spans.jsonl")).expect("spans");
    assert!(!kept.contains("twice"), "{kept}");
}

#[test]
fn friction_log_refuses_a_blank_or_endless_report() {
    let state = State::new("noticed-refused");
    let long = "é".repeat(4001);
    let report = |title: &str, actual: &str| {
        let args = [
            "friction-log",
            "--title",
            title,
            "--expected",
            "x",
            "--actual",
            actual,
        ];
        state.run(REPLIES, &args)
    };

    assert_eq!(report(" ", "y")["message"], "invalid_args title is empty");
    assert_eq!(
        report("t", &long)["message"],
        "invalid_args actual is over 4000 characters"
    );
    assert_eq!(state.run(REPLIES, &["friction"]), json!([]));
    let most: String = long.chars().skip(1).collect();
    assert!(report("t", &most).is_string());
}

#[test]
fn logs_of_a_plugin_that_never_ran_is_empty() {
    assert_eq!(State::new("none").run(REPLIES, &["logs"]), json!([]));
}
