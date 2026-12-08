//! The front sends each call to a worker it starts through the plugin's
//! isolation; the worker runs the tool and replies.
//!
//! One worker per call, over its stdio: one request line in, one reply line
//! out, each at most `MAX_MESSAGE` bytes, and at most `MAX_WORKERS` at once.
//! A call settles on the reply, on the worker closing its output, and on
//! `CALL_TIMEOUT`, which kills the worker.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_core::{Content, Grants};
use tack_plugin::{Cx, Forward, Isolation, Tool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::runtime::Runtime;
use tokio::sync::Semaphore;

/// The argument that starts the plugin binary as a worker.
pub const WORKER_FLAG: &str = "--tack-worker";

/// The largest request or reply line, in bytes.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// The most workers running at once; further calls wait their turn.
pub const MAX_WORKERS: usize = 4;

/// How long a call may wait and run before its worker is killed.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Serialize, Deserialize)]
struct Request {
    tool: String,
    args: Value,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Ok { text: String },
    Err { code: String, message: String },
}

/// The front's half: starts a worker for each call, confined to the part of
/// the grants its tool's needs name.
pub struct Front {
    isolation: Box<dyn Isolation>,
    /// The grants each tool's worker gets, by tool name.
    grants: HashMap<&'static str, Grants>,
    workers: Semaphore,
}

impl Front {
    pub fn forward(isolation: Box<dyn Isolation>, grants: &Grants, tools: &[Tool]) -> Forward {
        let grants = tools
            .iter()
            .map(|tool| (tool.name(), grants.narrowed(tool.required())))
            .collect();
        let front = Arc::new(Self {
            isolation,
            grants,
            workers: Semaphore::new(MAX_WORKERS),
        });

        Arc::new(move |tool, args| {
            let front = Arc::clone(&front);
            Box::pin(async move { front.call(tool, args).await })
        })
    }

    async fn call(&self, tool: &str, args: Value) -> Result<Content, incur::Error> {
        let request = Request {
            tool: tool.to_owned(),
            args,
        };
        let mut line = serde_json::to_vec(&request).map_err(|error| failed(&error))?;
        line.push(b'\n');
        if line.len() > MAX_MESSAGE {
            return Err(failed(&format!("request over {MAX_MESSAGE} bytes")));
        }

        let reply = tokio::time::timeout(CALL_TIMEOUT, self.run(tool, &line))
            .await
            .map_err(|_| failed(&format!("no reply within {}s", CALL_TIMEOUT.as_secs())))??;

        match reply {
            Reply::Ok { text } => Ok(Content::text(text)),
            Reply::Err { code, message } => Err(incur::Error::new(code, message)),
        }
    }

    async fn run(&self, tool: &str, line: &[u8]) -> Result<Reply, incur::Error> {
        let _turn = self
            .workers
            .acquire()
            .await
            .map_err(|error| failed(&error))?;

        exchange(self.spawn(tool)?, line).await
    }

    fn spawn(&self, tool: &str) -> Result<Child, incur::Error> {
        let grants = self
            .grants
            .get(tool)
            .ok_or_else(|| incur::Error::new("unknown_tool", format!("unknown_tool {tool}")))?;
        let worker = std::env::current_exe().map_err(|error| failed(&error))?;
        let command = self
            .isolation
            .command(grants, &worker, &[WORKER_FLAG])
            .map_err(|error| incur::Error::new(error.code(), error.to_string()))?;

        Command::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| incur::Error::new("worker_spawn", format!("worker_spawn {error}")))
    }
}

/// Sends `line`, closes the worker's input, and reads its reply to the end.
async fn exchange(mut child: Child, line: &[u8]) -> Result<Reply, incur::Error> {
    if let Some(mut stdin) = child.stdin.take() {
        // A worker that exits before reading is reported by its status below.
        let _ = stdin.write_all(line).await;
    }

    let mut out = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let limit = u64::try_from(MAX_MESSAGE).map_or(u64::MAX, |max| max.saturating_add(1));
        stdout
            .take(limit)
            .read_to_end(&mut out)
            .await
            .map_err(|error| failed(&error))?;
    }
    if out.len() > MAX_MESSAGE {
        return Err(failed(&format!("reply over {MAX_MESSAGE} bytes")));
    }
    let status = child.wait().await.map_err(|error| failed(&error))?;

    let text = out.strip_suffix(b"\n").unwrap_or(&out);
    if text.is_empty() {
        return Err(failed(&format!("worker exited ({status}) without a reply")));
    }
    serde_json::from_slice(text).map_err(|error| failed(&format!("unreadable reply: {error}")))
}

fn failed(reason: &dyn std::fmt::Display) -> incur::Error {
    incur::Error::new("worker_failed", format!("worker_failed {reason}"))
}

/// The worker's half: reads one request from `input`, runs its tool, and
/// writes one reply to `output`.
///
/// # Errors
///
/// The error writing the reply; every other failure is the reply.
pub fn serve(tools: &[Tool], input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let reply = match read_request(input) {
        Ok(request) => run(tools, request, &runtime),
        Err(reason) => Reply::Err {
            code: "bad_request".to_owned(),
            message: format!("bad_request {reason}"),
        },
    };
    let mut line = serde_json::to_vec(&reply).map_err(io::Error::other)?;
    line.push(b'\n');

    output.write_all(&line)?;
    output.flush()
}

fn read_request(input: impl BufRead) -> Result<Request, String> {
    let limit = u64::try_from(MAX_MESSAGE).map_or(u64::MAX, |max| max.saturating_add(1));
    let mut line = Vec::new();
    input
        .take(limit)
        .read_until(b'\n', &mut line)
        .map_err(|error| error.to_string())?;
    if line.len() > MAX_MESSAGE {
        return Err(format!("request over {MAX_MESSAGE} bytes"));
    }

    serde_json::from_slice(&line).map_err(|error| error.to_string())
}

fn run(tools: &[Tool], request: Request, runtime: &Runtime) -> Reply {
    let Some(tool) = tools.iter().find(|tool| tool.name() == request.tool) else {
        return Reply::Err {
            code: "unknown_tool".to_owned(),
            message: format!("unknown_tool {}", request.tool),
        };
    };
    match runtime.block_on(tool.call(request.args, Cx::new())) {
        Ok(content) => Reply::Ok {
            text: content.as_text().to_owned(),
        },
        Err(error) => Reply::Err {
            code: error.code().to_owned(),
            message: error.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use incur::Schema;
    use tack_core::Deny;
    use tack_plugin::{handler, tool};

    use super::*;

    #[derive(Deserialize, Schema)]
    struct Greet {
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
            path: "/x".to_owned(),
        })
    }

    /// The reply `serve` writes for `input`.
    fn reply(input: &[u8]) -> Option<(String, Reply)> {
        let mut output = Vec::new();
        serve(&[tool!(greet), tool!(refuse)], input, &mut output).ok()?;
        let text = String::from_utf8(output).ok()?;
        let reply = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
        Some((text, reply))
    }

    fn err(code: &str, message: &str) -> Reply {
        Reply::Err {
            code: code.to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn a_request_runs_its_tool_and_replies_on_one_line() {
        let found = reply(b"{\"tool\":\"greet\",\"args\":{\"name\":\"ada\"}}\n");

        assert_eq!(
            found,
            Some((
                "{\"ok\":{\"text\":\"hello ada\"}}\n".to_owned(),
                Reply::Ok {
                    text: "hello ada".to_owned()
                }
            ))
        );
    }

    #[test]
    fn a_deny_and_bad_arguments_reply_by_code() {
        let denied = reply(br#"{"tool":"refuse","args":{"name":"a"}}"#).map(|(_, r)| r);
        let invalid = reply(br#"{"tool":"greet","args":{}}"#).map(|(_, r)| r);

        assert_eq!(denied, Some(err("fs_denied", "fs_denied /x")));
        assert!(
            matches!(invalid, Some(Reply::Err { ref code, .. }) if code == "invalid_args"),
            "{invalid:?}"
        );
    }

    #[test]
    fn an_unknown_tool_is_named() {
        let found = reply(br#"{"tool":"grant","args":{}}"#).map(|(_, r)| r);

        assert_eq!(found, Some(err("unknown_tool", "unknown_tool grant")));
    }

    #[test]
    fn a_malformed_or_oversized_request_is_bad_request() {
        let malformed = reply(b"not json\n").map(|(_, r)| r);
        let mut oversized = vec![b' '; MAX_MESSAGE];
        oversized.extend_from_slice(b"{}\n");
        let oversized = reply(&oversized).map(|(_, r)| r);

        assert!(
            matches!(malformed, Some(Reply::Err { ref code, .. }) if code == "bad_request"),
            "{malformed:?}"
        );
        assert_eq!(
            oversized,
            Some(err(
                "bad_request",
                &format!("bad_request request over {MAX_MESSAGE} bytes")
            ))
        );
    }

    #[test]
    fn a_request_of_exactly_the_limit_is_read() {
        let body = br#"{"tool":"greet","args":{"name":"a"}}"#;
        let mut exact = vec![b' '; MAX_MESSAGE - body.len()];
        exact.extend_from_slice(body);

        let found = reply(&exact).map(|(_, r)| r);

        assert_eq!(
            found,
            Some(Reply::Ok {
                text: "hello a".to_owned()
            })
        );
    }
}
