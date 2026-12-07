//! The built `filesystem` binary writes through its `write-file` command.

#![cfg(test)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output};

use common::Scratch;

fn write_file(path: &std::path::Path, content: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_filesystem"))
        .arg("write-file")
        .arg("--path")
        .arg(path)
        .arg("--content")
        .arg(content)
        .output()
        .expect("run filesystem")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn write_file_creates_the_file() {
    let scratch = Scratch::new("write");
    let target = scratch.0.join("notes.md");

    let out = write_file(&target, "hi");

    let stdout = text(&out.stdout);
    assert!(
        out.status.success(),
        "stdout: {stdout}\nstderr: {}",
        text(&out.stderr)
    );
    assert!(
        stdout.contains(&format!("wrote {}", target.display())),
        "stdout: {stdout}"
    );
    let written = fs::read_to_string(&target).expect("read back");
    assert_eq!(written, "hi");
}

#[test]
fn write_file_overwrites_the_file() {
    let scratch = Scratch::new("overwrite");
    let target = scratch.0.join("notes.md");
    fs::write(&target, "old content").expect("seed");

    let out = write_file(&target, "new");

    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    let written = fs::read_to_string(&target).expect("read back");
    assert_eq!(written, "new");
}

#[test]
fn refused_write_is_a_named_deny() {
    let scratch = Scratch::new("refused");
    fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o555)).expect("make read-only");
    let target = scratch.0.join("notes.md");

    let out = write_file(&target, "hi");

    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!out.status.success(), "output: {all}");
    assert!(all.contains("code: fs_denied"), "output: {all}");
    assert!(
        all.contains(&format!("fs_denied {}", target.display())),
        "output: {all}"
    );
    assert!(!target.exists());
}

#[test]
fn help_names_the_plugin_and_its_tools() {
    let out = Command::new(env!("CARGO_BIN_EXE_filesystem"))
        .arg("--help")
        .output()
        .expect("run filesystem");

    let stdout = text(&out.stdout);
    assert!(out.status.success(), "stderr: {}", text(&out.stderr));
    assert!(
        stdout.starts_with("filesystem — File tools confined to granted folders\n"),
        "stdout: {stdout}"
    );
    assert!(
        stdout.contains("Usage: filesystem <command>"),
        "stdout: {stdout}"
    );
    assert!(
        stdout.contains("  write-file  Create a file, or overwrite one\n"),
        "stdout: {stdout}"
    );
}
