//! The built plugin answers each harness's own hook input through its
//! sandboxed worker, and logs each run.

#![cfg(test)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "tack-note-check-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("home")).expect("scratch home");
        Self(dir)
    }

    /// `note-check --tack-hook harness` with `input` on standard input.
    fn hook(&self, harness: &[&str], input: &Value) -> Output {
        tack_exec();
        let mut child = self
            .note_check()
            .arg("--tack-hook")
            .args(harness)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start note-check");
        let written = child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.to_string().as_bytes());
        // A refused run may exit before it reads the event.
        if let Err(error) = written {
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
        }
        child.wait_with_output().expect("note-check output")
    }

    /// The built plugin, with this scratch folder's home.
    fn note_check(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_note-check"));
        command
            .env("HOME", self.0.join("home"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env_remove("XDG_CONFIG_HOME");
        command
    }

    /// What `note-check <args> --json` prints.
    fn json(&self, args: &[&str]) -> Value {
        let out = self
            .note_check()
            .args(args)
            .arg("--json")
            .output()
            .expect("run note-check");
        serde_json::from_str(&stdout(&out)).expect("JSON")
    }

    fn log(&self) -> String {
        fs::read_to_string(self.0.join("state/note-check/hooks.log")).unwrap_or_default()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Puts a current `tack-exec` beside `note-check`, once per test process,
/// built in a folder of its own and renamed into place.
fn tack_exec() {
    static BUILT: OnceLock<()> = OnceLock::new();

    BUILT.get_or_init(|| {
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_note-check"));
        let profile = binary.parent().expect("profile folder");
        let target = profile
            .parent()
            .expect("target folder")
            .join("tack-exec-for-note-check");
        let name = profile.file_name().expect("profile name");
        let cargo_profile = if name == "debug" {
            "dev".as_ref()
        } else {
            name
        };
        let out = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "tack-exec", "--profile"])
            .arg(cargo_profile)
            .arg("--target-dir")
            .arg(&target)
            .output()
            .expect("run cargo build");
        assert!(out.status.success(), "building tack-exec: {out:?}");

        let staged = profile.join(format!(".tack-exec-nc-{}", std::process::id()));
        fs::copy(target.join(name).join("tack-exec"), &staged).expect("copy tack-exec");
        fs::rename(&staged, profile.join("tack-exec")).expect("move tack-exec into place");
    });
}

fn pre_tool_use(tool: &str, path: &Path) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "tool_input": { "file_path": path, "content": "hi" },
    })
}

fn stdout(out: &Output) -> String {
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn claude_code_gets_a_deny_for_a_protected_write_and_nothing_otherwise() {
    let scratch = Scratch::new("claude");

    let denied = stdout(&scratch.hook(
        &["claude", "ToolBefore"],
        &pre_tool_use("Write", Path::new("/w/protected/a.md")),
    ));
    let allowed = stdout(&scratch.hook(
        &["claude", "ToolBefore"],
        &pre_tool_use("Write", Path::new("/w/a.md")),
    ));

    assert_eq!(
        serde_json::from_str::<Value>(&denied).ok(),
        Some(json!({ "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "note-check: protected/ is read-only (Write)",
        } }))
    );
    assert_eq!(allowed, "");
    // A shell call is outside note_check's `.only`: it never runs.
    let shell = stdout(&scratch.hook(
        &["claude", "ToolBefore"],
        &json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": { "command": "touch protected/a.md" },
        }),
    ));
    assert_eq!(shell, "");
    let log = scratch.log();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert!(
        lines.first().is_some_and(|line| line.ends_with(
            " claude ToolBefore Write [write] deny: note-check: protected/ is read-only (Write)"
        )),
        "{log}"
    );
    assert!(
        lines
            .get(1)
            .is_some_and(|line| line.ends_with(" claude ToolBefore Write [write] allow")),
        "{log}"
    );
}

#[test]
fn pi_and_opencode_get_tack_verdicts() {
    let scratch = Scratch::new("pi");
    let event = json!({
        "hook": "ToolBefore",
        "payload": { "tool": "write", "input": { "path": "protected/a.md" } },
    });

    for harness in ["pi", "opencode"] {
        let verdict = stdout(&scratch.hook(&[harness], &event));

        assert_eq!(
            serde_json::from_str::<Value>(&verdict).ok(),
            Some(json!({
                "verdict": "deny",
                "reason": "note-check: protected/ is read-only (write)",
            }))
        );
    }
}

#[test]
fn a_call_s_hooks_leave_spans_in_one_trace() {
    let scratch = Scratch::new("spans");
    let mut call = pre_tool_use("Write", Path::new("/w/protected/a.md"));
    call["session_id"] = json!("s1");
    call["tool_use_id"] = json!("toolu_1");
    stdout(&scratch.hook(&["claude", "ToolBefore"], &call));
    stdout(&scratch.hook(&["claude", "ToolBefore"], &call));

    let kept =
        fs::read_to_string(scratch.0.join("state/note-check/spans.jsonl")).unwrap_or_default();

    let spans: Vec<Value> = kept
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    assert_eq!(spans.len(), 2, "{kept}");
    assert_eq!(spans[0]["trace_id"], spans[1]["trace_id"], "{kept}");
    assert_eq!(spans[0]["outcome"], "deny", "{kept}");
    assert!(!kept.contains("protected"), "{kept}");
}

/// Takes one request, answers it, and returns its head and body.
fn collect(server: &TcpListener) -> (String, Value) {
    let (mut stream, _) = server.accept().expect("a request");
    let mut reader = BufReader::new(stream.try_clone().expect("clone"));
    let (mut head, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("header");
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().expect("length");
        }
        if line == "\r\n" {
            break;
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).expect("body");
    write!(stream, "HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").expect("answer");
    (head, serde_json::from_slice(&body).expect("JSON"))
}

/// Runs `security` with the Keychains of `scratch`'s home, not the user's.
#[cfg(target_os = "macos")]
fn security(scratch: &Scratch, args: &[&str]) {
    let out = Command::new("/usr/bin/security")
        .args(args)
        .env("HOME", scratch.0.join("home"))
        .output()
        .expect("run security");
    assert!(out.status.success(), "{args:?}: {out:?}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_collector_gets_its_secret_from_keychain_only_once_granted() {
    const TOKEN: &str = "token-for-a-test";
    let scratch = Scratch::new("secret");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", server.local_addr().expect("address"));
    let call = pre_tool_use("Write", Path::new("/w/protected/a.md"));
    let hook = || stdout(&scratch.hook(&["claude", "ToolBefore"], &call));
    let state = |wanted: &str| {
        let began = Instant::now();
        loop {
            let rows = scratch.json(&["telemetry"]);
            let state = rows[0]["state"].as_str().unwrap_or_default().to_owned();
            if state.starts_with(wanted) {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{rows}");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let keychains = scratch.0.join("home/Library/Keychains");
    fs::create_dir_all(&keychains).expect("a Keychain folder");
    fs::create_dir_all(scratch.0.join("home/Library/Preferences")).expect("preferences");
    let keychain = keychains.join("test.keychain-db");
    let keychain = keychain.to_str().expect("UTF-8");
    security(&scratch, &["create-keychain", "-p", "test", keychain]);
    security(&scratch, &["list-keychains", "-d", "user", "-s", keychain]);

    scratch.json(&["telemetry", "--otlp", &url, "--secret", "grafana"]);
    scratch.json(&["grant", "--host", "127.0.0.1"]);
    hook();
    state("secret_denied grafana: allow it with grant --secret grafana");
    scratch.json(&["grant", "--secret", "grafana"]);
    hook();
    state("secret_missing grafana: add it with security add-generic-password");
    security(
        &scratch,
        &[
            "add-generic-password",
            "-s",
            "tack",
            "-a",
            "grafana",
            "-w",
            TOKEN,
            keychain,
        ],
    );
    server.set_nonblocking(true).expect("nonblocking");
    assert!(server.accept().is_err(), "sent without its secret");
    server.set_nonblocking(false).expect("blocking");
    hook();
    let (head, sent) = collect(&server);
    state("ok");

    assert!(
        head.lines()
            .any(|line| line.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}"))),
        "{head}"
    );
    assert!(!sent.to_string().contains(TOKEN));
    for folder in ["state/note-check", "home/.config/note-check"] {
        for file in fs::read_dir(scratch.0.join(folder)).expect(folder) {
            let file = file.expect("entry").path();
            let kept = fs::read(&file).expect("a file");
            assert!(
                !String::from_utf8_lossy(&kept).contains(TOKEN),
                "{}",
                file.display()
            );
        }
    }
}

#[test]
fn a_collector_gets_spans_only_once_its_host_is_granted() {
    let scratch = Scratch::new("sinks");
    let database = scratch.0.join("traces.db");
    let named = database.to_str().expect("UTF-8");
    let server = TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", server.local_addr().expect("address"));
    let call = pre_tool_use("Write", Path::new("/w/protected/a.md"));
    let hook = || stdout(&scratch.hook(&["claude", "ToolBefore"], &call));
    scratch.json(&["telemetry", "--otlp", &url, "--sqlite", named]);

    hook();
    let began = Instant::now();
    let rows = loop {
        let rows = scratch.json(&["telemetry"]);
        if rows[0]["state"] == "ok" || began.elapsed() > Duration::from_secs(20) {
            break rows;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        rows,
        json!([
            {"sink": format!("sqlite {named}"), "chosen_by": "user", "state": "ok"},
            {
                "sink": format!("otlp {url}"),
                "chosen_by": "user",
                "state": "net_denied 127.0.0.1: allow it with grant --host 127.0.0.1; 1 waiting",
            },
        ])
    );
    // The collector's turn comes right after the database's.
    std::thread::sleep(Duration::from_millis(500));
    server.set_nonblocking(true).expect("nonblocking");
    assert!(server.accept().is_err(), "sent without a grant");
    server.set_nonblocking(false).expect("blocking");

    scratch.json(&["grant", "--host", "127.0.0.1"]);
    hook();
    let (_, sent) = collect(&server);
    let spans = sent["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .expect("spans");
    let logged = scratch.json(&["logs"]);
    let logged = logged.as_array().expect("rows");
    assert_eq!(spans.len(), 2, "{sent}");
    assert!(
        spans
            .iter()
            .zip(logged)
            .all(|(span, row)| span["traceId"] == row["trace"]),
        "{sent}"
    );
    assert!(!sent.to_string().contains("protected"), "{sent}");
}

#[test]
fn an_unknown_harness_is_refused_by_name() {
    let scratch = Scratch::new("usage");

    let out = scratch.hook(&["cursor"], &json!({}));

    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("--tack-hook opencode|claude|codex|pi [hook]")
    );
}
