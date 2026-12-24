//! The built todos keeps a project's list through its sandboxed workers: the
//! tool writes it, and the `Idle` hook of a later process names what is open.

#![cfg(test)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Two projects, neither granted, and the granted folder of lists.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("tack-todos-{name}-{}-{nanos}", std::process::id()));
        for folder in ["home", "a", "b", "data/todos", "config/todos"] {
            fs::create_dir_all(dir.join(folder)).expect("scratch");
        }
        Self(dir.canonicalize().expect("canonical"))
    }

    fn grant(&self) {
        let folder = self.0.join("config/todos");
        let file = folder.join("grants.toml");
        fs::write(
            &file,
            format!("write = [{:?}]\n", self.0.join("data/todos")),
        )
        .expect("grants");
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).expect("chmod");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
    }

    /// What `todos <args>` prints in `project` for `input`.
    fn todos(&self, project: &str, args: &[&str], input: &str) -> String {
        self.todos_with(project, args, input, &[])
    }

    /// The same with `env` set.
    fn todos_with(
        &self,
        project: &str,
        args: &[&str],
        input: &str,
        env: &[(&str, &Path)],
    ) -> String {
        tack_exec();
        let mut child = Command::new(env!("CARGO_BIN_EXE_todos"))
            .args(args)
            .current_dir(self.0.join(project))
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env_remove("CLAUDE_PROJECT_DIR")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start todos");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(input.as_bytes())
            .expect("write the input");
        let out = child.wait_with_output().expect("todos output");
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).expect("UTF-8")
    }

    /// The result of the agent's `todo_write` call.
    fn write(&self, project: &str, todos: &Value) -> Value {
        let requests = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "1"},
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "todo_write",
                "arguments": {"todos": todos},
            }}),
        ];
        let input = requests.map(|line| line.to_string()).join("\n") + "\n";
        self.todos(project, &["--mcp"], &input)
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a JSON-RPC line"))
            .find(|response| response["id"] == 2)
            .expect("the call's reply")["result"]
            .clone()
    }

    /// The verdict when the agent stops after a user message.
    fn idle(&self, project: &str) -> Value {
        let event = json!({ "hook": "Idle", "payload": { "nudged": false } });
        let verdict = self.todos(project, &["--tack-hook", "opencode"], &event.to_string());
        serde_json::from_str(&verdict).expect("a verdict")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Puts a current `tack-exec` beside `todos`, once per test process.
fn tack_exec() {
    static BUILT: OnceLock<()> = OnceLock::new();

    BUILT.get_or_init(|| {
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_todos"));
        let profile = binary.parent().expect("profile folder");
        let target = profile
            .parent()
            .expect("target folder")
            .join("tack-exec-for-todos");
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

        let staged = profile.join(format!(".tack-exec-td-{}", std::process::id()));
        fs::copy(target.join(name).join("tack-exec"), &staged).expect("copy tack-exec");
        fs::rename(&staged, profile.join("tack-exec")).expect("move tack-exec into place");
    });
}

fn allow() -> Value {
    json!({ "verdict": "allow" })
}

#[test]
fn open_todos_are_named_once_when_the_agent_stops_in_their_project() {
    let scratch = Scratch::new("open");
    scratch.grant();

    let result = scratch.write(
        "a",
        &json!([
            { "content": "Backfill old rows", "status": "in_progress" },
            { "content": "Read the schema", "status": "completed" },
        ]),
    );
    assert_ne!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(text.contains("1 of 2 todos open"), "{result}");

    assert_eq!(scratch.idle("b"), allow());
    let first = scratch.idle("a");
    assert_eq!(first["verdict"], "annotate", "{first}");
    let reminder = first["fields"]["text"].as_str().unwrap_or_default();
    assert!(reminder.contains("\n- [>] Backfill old rows\n"), "{first}");
    assert!(!reminder.contains("Read the schema"), "{first}");
    assert_eq!(scratch.idle("a"), allow());
}

/// Claude Code runs a hook in the folder the agent last changed to.
#[test]
fn claude_s_reminder_is_for_the_project_not_the_folder_the_hook_runs_in() {
    let scratch = Scratch::new("claude");
    scratch.grant();
    scratch.write("a", &json!([{ "content": "Kept", "status": "pending" }]));
    let stop = json!({ "hook_event_name": "Stop", "stop_hook_active": false }).to_string();
    let args = |harness| ["--tack-hook", harness, "Idle"];
    let project = scratch.0.join("a");
    let named = [("CLAUDE_PROJECT_DIR", project.as_path())];

    let codex = scratch.todos_with("b", &args("codex"), &stop, &named);
    let claude = scratch.todos_with("b", &args("claude"), &stop, &named);

    assert_eq!(codex, "");
    assert!(claude.contains("- [ ] Kept"), "{claude}");
}

#[test]
fn a_malformed_list_leaves_the_kept_one() {
    let scratch = Scratch::new("malformed");
    scratch.grant();
    scratch.write("a", &json!([{ "content": "Kept", "status": "pending" }]));

    let refused = scratch.write("a", &json!([{ "content": "x", "status": "someday" }]));

    assert_eq!(refused["isError"], true, "{refused}");
    let reminder = scratch.idle("a");
    assert!(reminder.to_string().contains("- [ ] Kept"), "{reminder}");
}

#[test]
fn without_the_grant_nothing_is_kept_and_the_agent_stops_as_before() {
    let scratch = Scratch::new("ungranted");

    assert_eq!(scratch.idle("a"), allow());
    let log = fs::read_to_string(scratch.0.join("state/todos/hooks.log")).unwrap_or_default();
    assert!(log.ends_with(" not granted: FsRead, FsWrite\n"), "{log}");
}
