//! `telemetry` sends the plugin's spans on, and changes where while a server
//! runs.

#![cfg(test)]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{Scratch, all};
use serde_json::{Value, json};

/// Runs `filesystem <args> --json`: what it printed, and whether it worked.
fn run(scratch: &Scratch, args: &[&str]) -> (Value, bool) {
    let out = scratch
        .filesystem()
        .args(args)
        .arg("--json")
        .output()
        .expect("run");
    let value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| all(&out).into());
    (value, out.status.success())
}

/// The spans in the file at `path`, once there are `count`.
fn sent(path: &Path, count: usize) -> Vec<Value> {
    let began = Instant::now();
    loop {
        let text = fs::read_to_string(path).unwrap_or_default();
        let spans: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).expect("a span"))
            .collect();
        if spans.len() >= count || began.elapsed() > Duration::from_secs(20) {
            return spans;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn traces(spans: &[Value], key: &str) -> Vec<Value> {
    spans.iter().map(|span| span[key].clone()).collect()
}

#[test]
fn a_running_server_s_calls_reach_a_file_chosen_after_it_started() {
    let scratch = Scratch::new("telemetry");
    scratch.grant_write();
    fs::write(scratch.0.join("notes.md"), "secret-text").expect("notes");
    let file = scratch.0.join("traces.jsonl");
    let mut server = scratch
        .filesystem()
        .arg("--mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut stdin = server.stdin.take().expect("stdin");
    let mut replies = BufReader::new(server.stdout.take().expect("stdout")).lines();
    let mut ask = |request: Value| {
        writeln!(stdin, "{request}").expect("request");
        replies.next().expect("a reply").expect("text")
    };
    let call = |id: u8| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
            "name": "read_text_file", "arguments": {"path": scratch.0.join("notes.md")},
        }})
    };
    ask(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
    );
    ask(call(2));
    assert!(!file.exists());

    let named = file.to_str().expect("UTF-8");
    let (rows, ok) = run(&scratch, &["telemetry", "--file", named]);
    let row = json!([{"sink": format!("file {named}"), "chosen_by": "user", "state": "1 waiting"}]);
    assert_eq!((rows, ok), (row, true));
    let reply = ask(call(3));
    assert!(reply.contains("secret-text"), "{reply}");

    let spans = sent(&file, 2);
    let (logged, _) = run(&scratch, &["logs"]);
    assert_eq!(
        traces(&spans, "trace_id"),
        traces(logged.as_array().expect("rows"), "trace")
    );
    assert_eq!(spans.len(), 2);
    let text = fs::read_to_string(&file).expect("file");
    assert!(
        !text.contains("secret") && !text.contains("notes"),
        "{text}"
    );

    drop(ask);
    drop(stdin);
    assert!(server.wait().expect("server").success());
}

#[test]
fn a_sink_that_fails_is_listed_with_its_reason_and_fails_no_call() {
    let scratch = Scratch::new("telemetry-failing");
    scratch.grant_write();
    let folder = scratch.0.to_str().expect("UTF-8");
    let missing = scratch.0.join("missing/traces.jsonl");
    let named = missing.to_str().expect("UTF-8");
    run(&scratch, &["telemetry", "--file", named]);

    assert!(run(&scratch, &["list-directory", "--path", folder]).1);

    let began = Instant::now();
    let state = loop {
        let (rows, _) = run(&scratch, &["telemetry"]);
        let state = rows[0]["state"].as_str().unwrap_or_default().to_owned();
        if state.starts_with("sink_io") || began.elapsed() > Duration::from_secs(20) {
            break state;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(
        state.starts_with("sink_io") && state.ends_with("; 1 waiting"),
        "{state}"
    );
}

#[test]
fn off_and_remove_change_the_choice_and_a_wrong_one_is_refused() {
    let scratch = Scratch::new("telemetry-choice");

    assert_eq!(run(&scratch, &["telemetry"]), (json!([]), true));
    let (refused, ok) = run(&scratch, &["telemetry", "--file", "traces.jsonl"]);
    assert!(
        !ok && refused.to_string().contains("sink_path"),
        "{refused}"
    );
    let (refused, ok) = run(&scratch, &["telemetry", "--off", "--remove"]);
    assert!(
        !ok && refused.to_string().contains("invalid_args"),
        "{refused}"
    );

    let choice = scratch.home().join(".config/filesystem/telemetry.toml");
    assert!(run(&scratch, &["telemetry", "--off"]).1);
    assert!(choice.exists());
    assert!(run(&scratch, &["telemetry", "--remove"]).1);
    assert!(!choice.exists());
}
