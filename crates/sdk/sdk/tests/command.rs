//! A tool's command runs its handler, and a deny reaches the caller by code.

use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;
use incur::{Cli, Io, Schema};
use serde::Deserialize;
use tack_core::{Content, Deny};
use tack_plugin::{Cx, tool};

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

#[derive(Deserialize, Schema)]
struct Noop {}

async fn greet(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("hello from greet"))
}

async fn refuse(_: Noop, _: Cx) -> Result<Content, Deny> {
    Err(Deny::FsDenied {
        path: "/refused".to_owned(),
    })
}

/// Runs `command` of a CLI holding `greet` and `refuse`; returns its code and output.
fn run(command: &str) -> (i32, String) {
    let cli = [tool!(greet), tool!(refuse)]
        .into_iter()
        .fold(Cli::new("p"), |cli, tool| {
            cli.command(tool.command_name(), tool.into_command())
        });
    let mut stdin = NoInput(VecDeque::new());
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut io = Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };

    let code = cli.serve_with(&[command.to_owned()], &mut io);

    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    (code, output)
}

#[test]
fn the_command_runs_the_handler() {
    let (code, output) = run("greet");

    assert_eq!(code, 0, "output: {output}");
    assert!(output.contains("hello from greet"), "output: {output}");
}

#[test]
fn a_deny_is_an_error_carrying_its_code_and_message() {
    let (code, output) = run("refuse");

    assert_ne!(code, 0, "output: {output}");
    assert!(output.contains("code: fs_denied"), "output: {output}");
    assert!(output.contains("fs_denied /refused"), "output: {output}");
}
