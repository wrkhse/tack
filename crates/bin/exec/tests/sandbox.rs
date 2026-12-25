//! A worker under tack-exec: what the operating system lets it do.
//!
//! The worker is this test binary, run as the `probe` fixture, which tries
//! one access and prints its outcome. Each refusal has a control run outside
//! the sandbox, so a probe that fails for another reason cannot pass.

use std::env;
use std::error::Error;
use std::fs;
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tack_core::Deny;
use tack_core::Grants;
use tack_sandbox::{LaunchError, Launcher, Network, Policy};

const DEADLINE: Duration = Duration::from_secs(15);

#[test]
fn a_granted_write_succeeds() {
    let root = Scratch::new().unwrap();
    let target = root.work.join("notes.md");

    assert_eq!(
        sandboxed(&root, &["write", path(&target).unwrap()]).unwrap(),
        "ok"
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "hi");
}

#[test]
fn an_ungranted_write_is_refused_by_name() {
    let root = Scratch::new().unwrap();
    let target = root.outside.join("notes.md");
    let denied = format!("fs_denied {}", target.display());

    assert_eq!(
        sandboxed(&root, &["write", path(&target).unwrap()]).unwrap(),
        denied
    );
    assert!(!target.exists());
    assert_eq!(direct(&["write", path(&target).unwrap()]).unwrap(), "ok");
}

#[test]
fn a_read_only_grant_reads_but_does_not_write() {
    let root = Scratch::new().unwrap();
    let notes = root.reference.join("notes.md");
    fs::write(&notes, "hi").unwrap();
    let fresh = root.reference.join("fresh.md");
    let denied = format!("fs_denied {}", fresh.display());

    assert_eq!(
        sandboxed(&root, &["read", path(&notes).unwrap()]).unwrap(),
        "ok"
    );
    assert_eq!(
        sandboxed(&root, &["write", path(&fresh).unwrap()]).unwrap(),
        denied
    );
    assert!(!fresh.exists());
}

#[test]
fn an_ungranted_read_is_refused_by_name() {
    let root = Scratch::new().unwrap();
    let secret = root.outside.join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    let denied = format!("fs_denied {}", secret.display());

    assert_eq!(
        sandboxed(&root, &["read", path(&secret).unwrap()]).unwrap(),
        denied
    );
    assert_eq!(direct(&["read", path(&secret).unwrap()]).unwrap(), "ok");
}

#[test]
fn dev_null_needs_no_grant_and_another_device_is_refused() {
    let root = Scratch::new().unwrap();

    assert_eq!(sandboxed(&root, &["write", "/dev/null"]).unwrap(), "ok");
    assert_eq!(sandboxed(&root, &["read", "/dev/null"]).unwrap(), "ok");
    assert_eq!(
        sandboxed(&root, &["write", "/dev/zero"]).unwrap(),
        "fs_denied /dev/zero"
    );
    assert_eq!(direct(&["write", "/dev/zero"]).unwrap(), "ok");
}

#[test]
fn a_network_connect_is_refused() {
    let root = Scratch::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();

    assert_eq!(
        sandboxed(&root, &["connect", &address]).unwrap(),
        "net_denied"
    );
    assert_eq!(direct(&["connect", &address]).unwrap(), "ok");
}

#[test]
fn tack_exec_refuses_a_program_other_than_the_policy_executable() {
    let root = Scratch::new().unwrap();
    let policy = root.policy().unwrap();
    let json = serde_json::to_string(&policy).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_tack-exec"));
    command.args([json.as_str(), "/bin/sh", "-c", "exit 0"]);
    let (code, _, stderr) = finish(command).unwrap();

    assert_eq!(code, Some(1));
    assert_eq!(
        stderr,
        "tack-exec: target program is not the policy's executable\n"
    );
}

/// The fixture the sandboxed worker runs: one access from `TACK_PROBE`.
#[test]
fn probe() {
    let Some(probe) = env::var_os("TACK_PROBE") else {
        return;
    };
    let probe = probe.to_string_lossy().into_owned();
    let outcome = match probe.split_once(' ') {
        Some(("write", target)) => fs_outcome(target, fs::write(target, "hi")),
        Some(("read", target)) => fs_outcome(target, fs::read(target).map(drop)),
        Some(("connect", address)) => match TcpStream::connect(address) {
            Ok(_) => "ok".to_owned(),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                "net_denied".to_owned()
            }
            Err(error) => format!("error {error}"),
        },
        _ => format!("unknown probe {probe}"),
    };

    println!("probe: {outcome}");
}

fn fs_outcome(target: &str, result: io::Result<()>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(error) => match Deny::fs(target, &error) {
            deny @ Deny::FsDenied { .. } => deny.to_string(),
            Deny::FsFailed { .. }
            | Deny::ExecDenied { .. }
            | Deny::ExecFailed { .. }
            | Deny::Invalid { .. }
            | Deny::Cancelled => format!("error {error}"),
        },
    }
}

fn sandboxed(root: &Scratch, probe: &[&str]) -> Result<String, Box<dyn Error>> {
    let launcher = Launcher::new(env!("CARGO_BIN_EXE_tack-exec"));
    let command = launcher
        .command(&root.policy()?, probe_args())
        .map_err(|error: LaunchError| error.to_string())?;

    outcome(command, probe)
}

fn direct(probe: &[&str]) -> Result<String, Box<dyn Error>> {
    let mut command = Command::new(env::current_exe()?);
    command.args(probe_args());

    outcome(command, probe)
}

const fn probe_args() -> [&'static str; 4] {
    ["--exact", "probe", "--nocapture", "--test-threads=1"]
}

fn outcome(mut command: Command, probe: &[&str]) -> Result<String, Box<dyn Error>> {
    command.env("TACK_PROBE", probe.join(" "));
    let (code, stdout, stderr) = finish(command)?;
    let line = stdout
        .lines()
        .find_map(|line| line.split_once("probe: ").map(|(_, outcome)| outcome));

    match (code, line) {
        (Some(0), Some(line)) => Ok(line.to_owned()),
        _ => Err(format!("probe exited {code:?}: {stdout}{stderr}").into()),
    }
}

/// Runs `command` to its end or kills it at the deadline.
fn finish(mut command: Command) -> Result<(Option<i32>, String, String), Box<dyn Error>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let began = Instant::now();

    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if began.elapsed() >= DEADLINE {
            child.kill()?;
            child.wait()?;
            return Err("worker did not exit before the deadline".into());
        }
        thread::sleep(Duration::from_millis(10));
    };

    Ok((
        status.code(),
        drain(&mut child, true)?,
        drain(&mut child, false)?,
    ))
}

fn drain(child: &mut Child, stdout: bool) -> io::Result<String> {
    let mut text = String::new();
    if stdout {
        child
            .stdout
            .take()
            .map(|mut pipe| pipe.read_to_string(&mut text))
            .transpose()?;
    } else {
        child
            .stderr
            .take()
            .map(|mut pipe| pipe.read_to_string(&mut text))
            .transpose()?;
    }

    Ok(text)
}

fn path(path: &Path) -> io::Result<&str> {
    path.to_str()
        .ok_or_else(|| io::Error::other("scratch path is not UTF-8"))
}

/// `work` is granted write, `reference` read, `outside` nothing.
struct Scratch {
    root: PathBuf,
    work: PathBuf,
    reference: PathBuf,
    outside: PathBuf,
}

impl Scratch {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);

        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("tack-exec-{}-{seq}", std::process::id());
        let root = env::temp_dir().canonicalize()?.join(name);
        let scratch = Self {
            work: root.join("work"),
            reference: root.join("reference"),
            outside: root.join("outside"),
            root,
        };
        for dir in [&scratch.work, &scratch.reference, &scratch.outside] {
            fs::create_dir_all(dir)?;
        }

        Ok(scratch)
    }

    fn policy(&self) -> io::Result<Policy> {
        Ok(Policy {
            grants: Grants::new(
                [self.reference.clone()].into(),
                [self.work.clone()].into(),
                std::collections::BTreeSet::new(),
            )
            .map_err(io::Error::other)?,
            network: Network::Blocked,
            executable: env::current_exe()?,
        })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
