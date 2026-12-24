//! A tool's command forwards its checked arguments; its handler runs only
//! through `Tool::call`, and a deny keeps its code.

use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use futures_core::Stream;
use incur::{Cli, Io, Schema};
use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{Content, Deny};
use tack_plugin::{CallError, Cx, Forward, Tool, handler, tool};

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

#[derive(Deserialize, Schema)]
struct Greet {
    /// Who to greet.
    name: String,
}

/// Greets
#[handler]
async fn greet(args: Greet, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text(format!("hello {}", args.name)))
}

/// Refuses
#[handler]
async fn refuse(_: Greet, _: Cx) -> Result<Content, Deny> {
    Err(Deny::FsDenied {
        path: "/refused".to_owned(),
    })
}

/// Runs `args` against a CLI of `tool` whose calls go to `forward`.
fn run(tool: Tool, forward: Forward, args: &[&str]) -> (i32, String) {
    let cli = Cli::new("p").command(
        tool.command_name(),
        tool.into_command(forward, Arc::new(|_, _| {})),
    );
    let mut stdin = NoInput(VecDeque::new());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut io = Io {
        env: &|_| None,
        stderr: &mut stderr,
        stdin: &mut stdin,
        stdout: &mut stdout,
        tty: false,
    };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();

    let code = cli.serve_with(&args, &mut io);

    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    (code, output)
}

fn block_on<F: std::future::Future>(future: F) -> Option<F::Output> {
    let runtime = tokio::runtime::Builder::new_current_thread().build().ok()?;
    Some(runtime.block_on(future))
}

#[test]
fn the_command_forwards_the_tool_name_and_its_arguments() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let forward: Forward = Arc::new(move |name, args, _| {
        log.lock().expect("log").push((name, args));
        Box::pin(async { Ok(Content::text("forwarded")) })
    });

    let (code, output) = run(tool!(greet), forward, &["greet", "--name", "ada"]);

    assert_eq!(code, 0, "output: {output}");
    assert!(output.contains("forwarded"), "output: {output}");
    assert_eq!(
        *seen.lock().expect("log"),
        [("greet", json!({"name": "ada"}))]
    );
}

#[test]
fn a_forwarded_error_reaches_the_caller_by_code() {
    let forward: Forward =
        Arc::new(|_, _, _| Box::pin(async { Err(incur::Error::new("fs_denied", "fs_denied /x")) }));

    let (code, output) = run(tool!(greet), forward, &["greet", "--name", "ada"]);

    assert_ne!(code, 0, "output: {output}");
    assert!(output.contains("code: fs_denied"), "output: {output}");
}

#[test]
fn call_runs_the_handler_and_names_its_deny() {
    let ok = block_on(tool!(greet).call(json!({"name": "ada"}), Cx::new()));
    let denied = block_on(tool!(refuse).call(json!({"name": "ada"}), Cx::new()));

    assert_eq!(ok, Some(Ok(Content::text("hello ada"))));
    let error = denied.and_then(Result::err);
    assert_eq!(
        error.as_ref().map(CallError::code),
        Some("fs_denied"),
        "{error:?}"
    );
    assert_eq!(
        error.map(|error| error.to_string()).as_deref(),
        Some("fs_denied /refused")
    );
}

#[test]
fn call_with_arguments_that_do_not_fit_is_invalid_args() {
    let error = block_on(tool!(greet).call(Value::Null, Cx::new())).and_then(Result::err);

    assert_eq!(error.as_ref().map(CallError::code), Some("invalid_args"));
    assert!(
        error
            .map(|error| error.to_string())
            .is_some_and(|text| text.starts_with("invalid_args "))
    );
}
