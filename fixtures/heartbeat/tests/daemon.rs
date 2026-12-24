//! The built plugin's `daemon` command runs its task in a sandboxed worker,
//! starts it again when it fails, and stops it when asked.

#![cfg(test)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStderr, Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LONG: Duration = Duration::from_secs(30);

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        tack_exec();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "tack-heartbeat-{name}-{}-{nanos}",
            std::process::id()
        ));
        for folder in ["home", "beats"] {
            fs::create_dir_all(dir.join(folder)).expect("scratch folder");
        }
        Self(fs::canonicalize(dir).expect("scratch path"))
    }

    /// The built plugin, with this scratch folder's home.
    fn heartbeat(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_heartbeat"));
        command
            .args(args)
            .env("HOME", self.0.join("home"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env(heartbeat::FOLDER, self.0.join("beats"))
            .env_remove("XDG_CONFIG_HOME");
        command
    }

    fn grant(&self) {
        let folder = self.0.join("beats");
        let out = self
            .heartbeat(&["grant", "--write", folder.to_str().expect("UTF-8")])
            .output()
            .expect("run grant");
        assert!(out.status.success(), "{out:?}");
    }

    fn daemon(&self) -> Daemon {
        let mut child = self
            .heartbeat(&["daemon"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the daemon");
        let log = BufReader::new(child.stderr.take().expect("stderr"));
        Daemon { child, log }
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.0.join("beats").join(name)).ok()
    }

    /// Waits until the task has beaten `count` times since it started.
    fn beats(&self, count: u64) {
        wait_for("beats", || {
            self.read("beats")
                .and_then(|beats| beats.parse::<u64>().ok())
                .is_some_and(|beats| beats >= count)
        });
    }

    fn order(&self, order: &str) {
        fs::write(self.0.join("beats/orders"), order).expect("give an order");
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A running `heartbeat daemon`, killed when a test ends early.
struct Daemon {
    child: Child,
    log: BufReader<ChildStderr>,
}

impl Daemon {
    /// Reads the log up to the next line that starts with `start`.
    fn logs(&mut self, start: &str) -> String {
        let mut seen = String::new();
        loop {
            let mut line = String::new();
            let read = self.log.read_line(&mut line).expect("read the log");
            assert!(read > 0, "no line {start:?} in: {seen}");
            if line.starts_with(start) {
                return line.trim_end().to_owned();
            }
            seen.push_str(&line);
        }
    }

    fn signal(&self, signal: &str) {
        let sent = Command::new("/bin/kill")
            .args([signal, &self.child.id().to_string()])
            .status()
            .expect("run kill");
        assert!(sent.success());
    }

    fn ended(&mut self) -> bool {
        self.child.try_wait().expect("wait").is_some()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < LONG, "no {what} after {LONG:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Puts a current `tack-exec` beside `heartbeat`, once per test process,
/// built in a folder of its own and renamed into place.
fn tack_exec() {
    static BUILT: OnceLock<()> = OnceLock::new();

    BUILT.get_or_init(|| {
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_heartbeat"));
        let profile = binary.parent().expect("profile folder");
        let target = profile
            .parent()
            .expect("target folder")
            .join("tack-exec-for-heartbeat");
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

        let staged = profile.join(format!(".tack-exec-hb-{}", std::process::id()));
        fs::copy(target.join(name).join("tack-exec"), &staged).expect("copy tack-exec");
        fs::rename(&staged, profile.join("tack-exec")).expect("move tack-exec into place");
    });
}

fn output(command: &mut Command) -> (Output, String) {
    let out = command.output().expect("run heartbeat");
    let text = [&out.stdout[..], &out.stderr[..]].concat();
    (out, String::from_utf8_lossy(&text).into_owned())
}

#[test]
fn without_its_grant_the_daemon_does_not_start() {
    let scratch = Scratch::new("ungranted");

    let (out, text) = output(&mut scratch.heartbeat(&["daemon"]));

    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("not_granted task beat needs FsWrite"),
        "{text}"
    );
    assert_eq!(scratch.read("beats"), None);
}

#[test]
fn the_task_writes_only_where_it_was_granted() {
    let scratch = Scratch::new("confined");
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).expect("a folder");
    scratch.grant();
    let mut command = scratch.heartbeat(&["daemon"]);
    command
        .env(heartbeat::FOLDER, &elsewhere)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("start the daemon");
    let log = BufReader::new(child.stderr.take().expect("stderr"));
    let mut daemon = Daemon { child, log };

    let failed = daemon.logs("task beat failed");

    assert!(failed.contains("fs_denied"), "{failed}");
    assert!(!elsewhere.join("beats").exists());
}

#[test]
fn a_task_that_fails_or_panics_starts_again_and_one_that_finishes_ends_the_daemon() {
    let scratch = Scratch::new("restarts");
    scratch.grant();
    let mut daemon = scratch.daemon();
    daemon.logs("task beat started");

    scratch.order("fail");
    let failed = daemon.logs("task beat failed");
    daemon.logs("task beat started");
    scratch.order("panic");
    let panicked = daemon.logs("task beat failed");
    daemon.logs("task beat started");
    scratch.order("finish");
    daemon.logs("task beat finished");

    assert_eq!(
        failed,
        "task beat failed, starts again in 1s: invalid_args told to fail"
    );
    assert!(
        panicked.starts_with("task beat failed, starts again in 2s: worker_failed"),
        "{panicked}"
    );
    assert!(daemon.child.wait().expect("wait").success());
}

#[test]
fn a_signal_lets_the_task_finish_its_work_then_ends_the_daemon() {
    for signal in ["-TERM", "-INT"] {
        let scratch = Scratch::new("signal");
        scratch.grant();
        let mut daemon = scratch.daemon();
        scratch.beats(2);

        daemon.signal(signal);
        wait_for("end", || daemon.ended());

        assert_eq!(scratch.read("stopped").as_deref(), Some(""), "{signal}");
        assert!(daemon.child.wait().expect("wait").success(), "{signal}");
    }
}

#[test]
fn a_killed_daemon_leaves_no_task_running() {
    let scratch = Scratch::new("killed");
    scratch.grant();
    let mut daemon = scratch.daemon();
    scratch.beats(2);

    daemon.child.kill().expect("kill the daemon");

    wait_for("stop", || scratch.read("stopped").is_some());
    let last = scratch.read("beats");
    std::thread::sleep(heartbeat::EVERY.saturating_mul(3));
    assert_eq!(scratch.read("beats"), last);
}
