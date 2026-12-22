//! The built plugin answers each harness's own hook input through its
//! sandboxed worker, and logs each run.

#![cfg(test)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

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
        let mut child = Command::new(env!("CARGO_BIN_EXE_note-check"))
            .arg("--tack-hook")
            .args(harness)
            .env("HOME", self.0.join("home"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env_remove("XDG_CONFIG_HOME")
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
