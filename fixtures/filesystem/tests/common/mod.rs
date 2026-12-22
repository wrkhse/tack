//! A scratch folder for the integration tests, removed on drop, with its own
//! home so the plugin reads and writes no real grants.

#![allow(dead_code, reason = "each test binary uses part of this module")]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "tack-filesystem-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("home")).expect("scratch home");
        Self(dir)
    }

    pub fn home(&self) -> PathBuf {
        self.0.join("home")
    }

    pub fn grants_toml(&self) -> PathBuf {
        self.home().join(".config/filesystem/grants.toml")
    }

    /// The built `filesystem` binary, with this scratch folder's home.
    pub fn filesystem(&self) -> Command {
        self.run(env!("CARGO_BIN_EXE_filesystem").as_ref())
    }

    /// `binary` with this scratch folder's home, and `tack-exec` built
    /// beside the workspace's `filesystem`.
    pub fn run(&self, binary: &std::path::Path) -> Command {
        tack_exec();
        let mut command = Command::new(binary);
        command
            .env("HOME", self.home())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_STATE_HOME");
        command
    }

    /// Runs `filesystem grant` with `args` and checks that it succeeded.
    pub fn grant(&self, args: &[&std::ffi::OsStr]) -> Output {
        let out = self
            .filesystem()
            .arg("grant")
            .args(args)
            .output()
            .expect("run grant");
        assert!(out.status.success(), "grant failed: {}", all(&out));
        out
    }

    /// Grants the scratch folder for writing.
    pub fn grant_write(&self) {
        self.grant(&["--write".as_ref(), self.0.as_os_str()]);
    }
}

/// Puts a current `tack-exec` beside `filesystem`, once per test process:
/// the plugin finds it there. `cargo test --workspace` has built it already;
/// `cargo test -p filesystem` has not.
///
/// Test processes run at once (nextest starts one per test), and cargo
/// replaces an uplifted binary on every build, even a fresh one: building
/// into `filesystem`'s own folder would make `tack-exec` vanish for a moment
/// under another test's call. So it is built in a folder of its own and
/// renamed into place, which no spawn can observe half done.
pub fn tack_exec() {
    static BUILT: OnceLock<()> = OnceLock::new();

    BUILT.get_or_init(|| {
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_filesystem"));
        let profile = binary.parent().expect("profile folder");
        let target = profile
            .parent()
            .expect("target folder")
            .join("tack-exec-for-tests");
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
        assert!(out.status.success(), "building tack-exec: {}", all(&out));

        let staged = profile.join(format!(".tack-exec-{}", std::process::id()));
        let copied = (0..50).any(|_| {
            fs::copy(target.join(name).join("tack-exec"), &staged).is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(20));
                false
            }
        });
        assert!(copied, "copying tack-exec");
        fs::rename(&staged, profile.join("tack-exec")).expect("move tack-exec into place");
    });
}

/// Standard output and error, as text.
pub fn all(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Sends `initialize`, `notifications/initialized` and `requests` (ids from 2),
/// closes stdin, and returns every response by id order.
pub fn session(scratch: &Scratch, requests: &[Value]) -> Vec<Value> {
    session_with(scratch.filesystem(), requests)
}

/// `session` with `command` as the plugin.
pub fn session_with(mut command: Command, requests: &[Value]) -> Vec<Value> {
    let mut child = command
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
