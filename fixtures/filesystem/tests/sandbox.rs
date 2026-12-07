//! Each call runs in a worker under `tack-exec`: a granted write succeeds, and
//! a write to a folder the user can write but did not grant is refused by the
//! operating system, over the CLI and `--mcp`. Without `tack-exec` a call
//! fails by name.

#![cfg(test)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{Scratch, all, session, session_with};
use serde_json::{Value, json};

/// A scratch folder with `work` granted for writing and `other` not granted.
struct Folders {
    scratch: Scratch,
    work: PathBuf,
    other: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let work = scratch.0.join("work");
        let other = scratch.0.join("other");
        fs::create_dir_all(&work).expect("work");
        fs::create_dir_all(&other).expect("other");
        scratch.grant(&["--write".as_ref(), work.as_os_str()]);
        Self {
            scratch,
            work,
            other,
        }
    }
}

fn write_file(scratch: &Scratch, path: &Path) -> Output {
    scratch
        .filesystem()
        .args(["write-file", "--content", "hi", "--path"])
        .arg(path)
        .output()
        .expect("run filesystem")
}

fn call_write_file(command: std::process::Command, path: &Path) -> Value {
    let responses = session_with(
        command,
        &[
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "write_file",
                "arguments": {"path": path, "content": "hi"},
            }}),
        ],
    );

    responses[1]["result"].clone()
}

/// The user can write `folder` outside the sandbox: a refusal inside it is
/// the sandbox's, not the folder's permissions.
fn assert_user_can_write(folder: &Path) {
    let probe = folder.join("probe.txt");
    fs::write(&probe, "x").expect("the user can write the folder");
    fs::remove_file(probe).expect("remove probe");
}

#[test]
fn a_granted_write_succeeds_through_the_worker() {
    let folders = Folders::new("granted");
    let target = folders.work.join("notes.md");

    let out = write_file(&folders.scratch, &target);

    assert!(out.status.success(), "output: {}", all(&out));
    assert!(all(&out).contains(&format!("wrote {}", target.display())));
    assert_eq!(fs::read_to_string(&target).expect("written"), "hi");
}

#[test]
fn an_ungranted_write_is_refused_by_the_os_over_the_cli() {
    let folders = Folders::new("cli-denied");
    let target = folders.other.join("notes.md");
    assert_user_can_write(&folders.other);

    let out = write_file(&folders.scratch, &target);

    let output = all(&out);
    assert!(!out.status.success(), "output: {output}");
    assert!(output.contains("code: fs_denied"), "output: {output}");
    assert!(
        output.contains(&format!("fs_denied {}", target.display())),
        "output: {output}"
    );
    assert!(!target.exists());
}

#[test]
fn an_ungranted_write_is_refused_by_the_os_over_mcp() {
    let folders = Folders::new("mcp-denied");
    let granted = folders.work.join("notes.md");
    let refused = folders.other.join("notes.md");
    assert_user_can_write(&folders.other);

    let ok = call_write_file(folders.scratch.filesystem(), &granted);
    let denied = call_write_file(folders.scratch.filesystem(), &refused);

    assert_ne!(ok["isError"], json!(true), "{ok}");
    assert_eq!(fs::read_to_string(&granted).expect("written"), "hi");
    assert_eq!(denied["isError"], json!(true), "{denied}");
    assert_eq!(denied["_meta"]["error"]["code"], "fs_denied", "{denied}");
    assert_eq!(
        denied["content"][0]["text"],
        format!("fs_denied {}", refused.display()),
        "{denied}"
    );
    assert!(!refused.exists());
}

#[test]
fn a_missing_tack_exec_is_a_named_error() {
    let folders = Folders::new("no-exec");
    let bin = folders.scratch.0.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let alone = bin.join("filesystem");
    fs::copy(env!("CARGO_BIN_EXE_filesystem"), &alone).expect("copy filesystem");
    let target = folders.work.join("notes.md");
    let expected = format!(
        "tack_exec_missing tack-exec is not beside {} or on PATH",
        alone.display()
    );

    let mut cli = folders.scratch.run(&alone);
    let out = cli
        .env("PATH", &bin)
        .args(["write-file", "--content", "hi", "--path"])
        .arg(&target)
        .output()
        .expect("run filesystem");
    let mut mcp = folders.scratch.run(&alone);
    mcp.env("PATH", &bin);
    let result = call_write_file(mcp, &target);

    let output = all(&out);
    assert!(!out.status.success(), "output: {output}");
    assert!(
        output.contains("code: tack_exec_missing"),
        "output: {output}"
    );
    assert!(output.contains(&expected), "output: {output}");
    assert_eq!(
        result["_meta"]["error"]["code"], "tack_exec_missing",
        "{result}"
    );
    assert_eq!(result["content"][0]["text"], expected, "{result}");
    assert!(!target.exists());
}

#[test]
fn listing_tools_starts_no_worker() {
    let folders = Folders::new("list");
    let responses = session(
        &folders.scratch,
        &[json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})],
    );

    let tools = responses[1]["result"]["tools"].as_array().map(Vec::len);
    assert_eq!(tools, Some(6), "{}", responses[1]);
}
