//! Each worker gets only the access its tool's needs name: a read-only tool's
//! worker is confined to read-only folders, even where the user granted
//! writes.

#![cfg(test)]

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::task::{Context, Poll};

use futures_core::Stream;
use incur::Schema;
use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{Content, Deny, Grants, Isolation, IsolationError, Need};
use tack_plugin::{Cx, handler, plugin, tool};
use tack_plugin_grants::{Asked, GrantsFile};

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

/// A worker that replies with the grants its isolation was handed.
struct Echo;

impl Isolation for Echo {
    fn command(&self, grants: &Grants, _: &Path, _: &[&str]) -> Result<Command, IsolationError> {
        let text = serde_json::to_string(grants).expect("grants as JSON");
        let reply = json!({ "ok": { "text": text } }).to_string();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "read request; printf '%s\\n' \"$0\"", &reply]);
        Ok(command)
    }
}

#[derive(Deserialize, Schema)]
struct Noop {}

/// Look at a folder
#[handler]
async fn look(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("unused"))
}

/// Change a folder
#[handler]
async fn change(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("unused"))
}

/// A scratch home granting `reference` for reading and `work` for writing.
fn granted(name: &str) -> (PathBuf, GrantsFile) {
    let home = std::env::temp_dir()
        .canonicalize()
        .expect("temp folder")
        .join(format!("tack-narrow-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    for folder in ["reference", "work"] {
        fs::create_dir_all(home.join(folder)).expect("folder");
    }
    let env_home = home.clone();
    let file = GrantsFile::locate("p", move |key| {
        (key == "HOME").then(|| env_home.clone().into())
    })
    .expect("a home");
    file.give(&Asked {
        read: vec!["~/reference".to_owned()],
        write: vec!["~/work".to_owned()],
        ..Asked::default()
    })
    .expect("grant");
    (home, file)
}

/// The grants the worker of `command` was handed, as JSON.
fn handed(file: &GrantsFile, command: &str) -> Value {
    let cli = tack_plugin_cli::cli(
        plugin("p")
            .tools([
                tool!(look).needs([Need::FsRead]),
                tool!(change).needs([Need::FsWrite]),
            ])
            .register(Echo),
        file,
        tack_plugin_telemetry::SpanLog::new(None),
    )
    .expect("a valid plugin");
    let mut stdin = NoInput(VecDeque::new());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut io = incur::Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };

    let code = cli.serve_with(&[command.to_owned(), "--json".to_owned()], &mut io);

    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&stderr));
    // The CLI prints a JSON text as the value it holds.
    serde_json::from_slice(&stdout).expect("grants JSON")
}

#[test]
fn a_read_only_tool_gets_every_granted_folder_read_only() {
    let (home, file) = granted("read");

    let grants = handed(&file, "look");

    fs::remove_dir_all(&home).expect("clean up");
    let (reference, work) = (home.join("reference"), home.join("work"));
    assert_eq!(grants, json!({ "read": [reference, work], "write": [] }));
}

#[test]
fn a_write_tool_gets_only_its_write_folders() {
    let (home, file) = granted("write");

    let grants = handed(&file, "change");

    fs::remove_dir_all(&home).expect("clean up");
    assert_eq!(grants, json!({ "read": [], "write": [home.join("work")] }));
}
