//! The front sends each call to a worker it starts through the plugin's
//! isolation; the worker runs the tool and replies.
//!
//! One worker per call, over its stdio: one request line in, one reply line
//! out, each at most `MAX_MESSAGE` bytes, and at most `MAX_WORKERS` at once.
//! A call settles on the reply, on the worker closing its output, and on
//! its tool's or hook's limit, `DEFAULT_LIMIT` unless it declares one,
//! which kills the worker.

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_core::{Content, Grants, HookName, Verdict};
use tack_plugin::{Call, Cx, Forward, HookHandler, Isolation, Tool};
use tack_plugin_telemetry::{Step, Steps};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::runtime::Runtime;
use tokio::sync::Semaphore;

use crate::origin::Origin;
use crate::spans::Recorder;

/// The argument that starts the plugin binary as a worker.
pub const WORKER_FLAG: &str = "--tack-worker";

/// The largest request or reply line, in bytes.
pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;

/// The most workers running at once; further calls wait their turn.
pub const MAX_WORKERS: usize = 4;

/// One call for a worker, and the folder its session works in.
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    #[serde(flatten)]
    run: Run,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<PathBuf>,
}

impl Request {
    fn new(run: Run, project: Option<PathBuf>) -> Self {
        Self {
            run,
            // A path that is not UTF-8 has no JSON form.
            project: project.filter(|path| path.to_str().is_some()),
        }
    }
}

/// What a worker runs: a tool with its arguments, or a hook with its payload.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Run {
    Tool { tool: String, args: Value },
    Hook { hook: HookName, payload: Value },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Ok { text: String },
    Verdict { verdict: Verdict },
    Err { code: String, message: String },
}

/// What a worker writes: its reply, and the steps the run took.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Answer {
    #[serde(flatten)]
    reply: Reply,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<Step>,
}

/// How a run ended, and the steps it took.
#[derive(Debug)]
pub struct Ran<T> {
    pub result: Result<T, incur::Error>,
    pub steps: Vec<Step>,
}

impl<T> Ran<T> {
    fn new(
        answer: Result<Answer, incur::Error>,
        read: impl FnOnce(Reply) -> Result<T, incur::Error>,
    ) -> Self {
        match answer {
            Ok(Answer { reply, steps }) => Self {
                result: read(reply),
                steps,
            },
            Err(error) => Err(error).into(),
        }
    }
}

impl<T> From<Result<T, incur::Error>> for Ran<T> {
    fn from(result: Result<T, incur::Error>) -> Self {
        Self {
            result,
            steps: Vec::new(),
        }
    }
}

/// The front's half: starts a worker for each call, confined to the part of
/// the grants its tool's or hook's needs name.
pub struct Front {
    isolation: Box<dyn Isolation>,
    /// The grants each tool's worker gets, and how long it may take, by
    /// tool name.
    grants: Vec<(&'static str, Grants, Duration)>,
    /// The same for each hook.
    hooks: Vec<(HookName, Grants, Duration)>,
    workers: Semaphore,
}

impl Front {
    pub fn new(
        isolation: Box<dyn Isolation>,
        grants: &Grants,
        tools: &[Tool],
        hooks: &[HookHandler],
    ) -> Self {
        Self {
            isolation,
            grants: tools
                .iter()
                .map(|tool| (tool.name(), grants.narrowed(tool.required()), tool.limit()))
                .collect(),
            hooks: hooks
                .iter()
                .map(|handler| {
                    let narrowed = grants.narrowed(handler.required());
                    (handler.hook(), narrowed, handler.limit())
                })
                .collect(),
            workers: Semaphore::new(MAX_WORKERS),
        }
    }

    pub fn forward(
        isolation: Box<dyn Isolation>,
        grants: &Grants,
        tools: &[Tool],
        recorder: Recorder,
    ) -> Forward {
        let front = Arc::new(Self::new(isolation, grants, tools, &[]));

        Arc::new(move |tool, args, meta| {
            let front = Arc::clone(&front);
            let recorder = recorder.clone();
            let origin = Origin::running(meta);
            Box::pin(async move {
                recorder
                    .tool(tool, origin.as_ref(), args, |args| front.call(tool, args))
                    .await
            })
        })
    }

    async fn call(&self, tool: &str, args: Value) -> Ran<Content> {
        let Some((_, grants, limit)) = self.grants.iter().find(|(name, ..)| *name == tool) else {
            let unknown = incur::Error::new("unknown_tool", format!("unknown_tool {tool}"));
            return Err(unknown).into();
        };
        let run = Run::Tool {
            tool: tool.to_owned(),
            args,
        };
        let request = Request::new(run, std::env::current_dir().ok());

        Ran::new(
            self.send(grants, *limit, &request).await,
            |reply| match reply {
                Reply::Ok { text } => Ok(Content::text(text)),
                Reply::Verdict { .. } => Err(failed(&"a tool replied with a verdict")),
                Reply::Err { code, message } => Err(incur::Error::new(code, message)),
            },
        )
    }

    /// Runs `hook`'s handler with `payload`, for a session in `project`, in
    /// a worker confined to the part of the grants its needs name.
    ///
    /// It fails with `unknown_hook` for a hook the plugin does not answer, the
    /// worker's error, or the handler's deny, by code.
    pub async fn hook(
        &self,
        hook: HookName,
        payload: Value,
        project: Option<PathBuf>,
    ) -> Ran<Verdict> {
        let Some((_, grants, limit)) = self.hooks.iter().find(|(answered, ..)| *answered == hook)
        else {
            let unknown = incur::Error::new("unknown_hook", format!("unknown_hook {hook}"));
            return Err(unknown).into();
        };
        let request = Request::new(Run::Hook { hook, payload }, project);

        Ran::new(
            self.send(grants, *limit, &request).await,
            |reply| match reply {
                Reply::Verdict { verdict } => Ok(verdict),
                Reply::Ok { .. } => Err(failed(&"a hook replied without a verdict")),
                Reply::Err { code, message } => Err(incur::Error::new(code, message)),
            },
        )
    }

    async fn send(
        &self,
        grants: &Grants,
        limit: Duration,
        request: &Request,
    ) -> Result<Answer, incur::Error> {
        let mut line = serde_json::to_vec(request).map_err(|error| failed(&error))?;
        line.push(b'\n');
        if line.len() > MAX_MESSAGE {
            return Err(failed(&format!("request over {MAX_MESSAGE} bytes")));
        }

        tokio::time::timeout(limit, self.run(grants, &line))
            .await
            .map_err(|_| failed(&format!("no reply within {}s", limit.as_secs())))?
    }

    async fn run(&self, grants: &Grants, line: &[u8]) -> Result<Answer, incur::Error> {
        let _turn = self
            .workers
            .acquire()
            .await
            .map_err(|error| failed(&error))?;

        exchange(self.spawn(grants)?, line).await
    }

    fn spawn(&self, grants: &Grants) -> Result<Child, incur::Error> {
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
async fn exchange(mut child: Child, line: &[u8]) -> Result<Answer, incur::Error> {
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

/// The worker's half: reads one request from `input`, runs its tool or hook,
/// and writes one reply to `output`.
///
/// # Errors
///
/// The error writing the reply; every other failure is the reply.
pub fn serve(
    tools: &[Tool],
    hooks: &[HookHandler],
    input: impl BufRead,
    mut output: impl Write,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let steps = Steps::default();
    let reply = reply(tools, hooks, read_request(input), &steps, &runtime);
    let mut answer = Answer {
        reply,
        steps: steps.take(),
    };
    let mut line = serde_json::to_vec(&answer).map_err(io::Error::other)?;
    // A call never fails because of its spans.
    if line.len() >= MAX_MESSAGE && !answer.steps.is_empty() {
        answer.steps.clear();
        line = serde_json::to_vec(&answer).map_err(io::Error::other)?;
    }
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

fn reply(
    tools: &[Tool],
    hooks: &[HookHandler],
    request: Result<Request, String>,
    steps: &Steps,
    runtime: &Runtime,
) -> Reply {
    let request = match request {
        Ok(request) => request,
        Err(reason) => {
            return Reply::Err {
                code: "bad_request".to_owned(),
                message: format!("bad_request {reason}"),
            };
        }
    };
    let cx = Cx::of(Call {
        project: request.project,
    })
    .keeping(steps);

    match request.run {
        Run::Tool { tool, args } => run(tools, &tool, args, cx, runtime),
        Run::Hook { hook, payload } => answer(hooks, hook, payload, cx, runtime),
    }
}

fn answer(
    hooks: &[HookHandler],
    hook: HookName,
    payload: Value,
    cx: Cx,
    runtime: &Runtime,
) -> Reply {
    let Some(handler) = hooks.iter().find(|handler| handler.hook() == hook) else {
        return Reply::Err {
            code: "unknown_hook".to_owned(),
            message: format!("unknown_hook {hook}"),
        };
    };
    if !handler.reaches(&payload) {
        return Reply::Verdict {
            verdict: Verdict::allow(),
        };
    }
    match runtime.block_on(handler.call(payload, cx)) {
        Ok(verdict) => Reply::Verdict { verdict },
        Err(error) => Reply::Err {
            code: error.code().to_owned(),
            message: error.to_string(),
        },
    }
}

fn run(tools: &[Tool], name: &str, args: Value, cx: Cx, runtime: &Runtime) -> Reply {
    let Some(tool) = tools.iter().find(|tool| tool.name() == name) else {
        return Reply::Err {
            code: "unknown_tool".to_owned(),
            message: format!("unknown_tool {name}"),
        };
    };
    match runtime.block_on(tool.call(args, cx)) {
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
    use tack_plugin::{ToolBefore, handler, hook, tool};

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

    /// Names the project folder
    #[handler]
    async fn place(_: Greet, cx: Cx) -> Result<Content, Deny> {
        Ok(Content::text(format!("{:?}", cx.call().project)))
    }

    /// Refuses
    #[handler]
    async fn refuse(_: Greet, _: Cx) -> Result<Content, Deny> {
        Err(Deny::FsDenied {
            path: "/x".to_owned(),
        })
    }

    /// Takes two steps, then replies with as many bytes as the name asks
    #[handler]
    async fn walk(args: Greet, cx: Cx) -> Result<Content, Deny> {
        drop(cx.span("open"));
        let _read = cx.span("read").content("3 pages");
        let size = args.name.parse().map_err(|_| Deny::Invalid {
            reason: "no size".to_owned(),
        })?;
        Ok(Content::text("x".repeat(size)))
    }

    async fn gate(call: ToolBefore, cx: Cx) -> Result<Verdict, Deny> {
        let _gate = cx.span("gate");
        if call.tool == "Bash" {
            return Err(Deny::Invalid {
                reason: "no shell".to_owned(),
            });
        }
        Ok(Verdict::deny(format!("no {}", call.tool)))
    }

    /// The reply `serve` writes for `input`.
    fn reply(input: &[u8]) -> Option<(String, Reply)> {
        answer(input).map(|(text, answer)| (text, answer.reply))
    }

    fn answer(input: &[u8]) -> Option<(String, Answer)> {
        let mut output = Vec::new();
        serve(
            &[tool!(greet), tool!(place), tool!(refuse), tool!(walk)],
            &[hook!(gate)],
            input,
            &mut output,
        )
        .ok()?;
        let text = String::from_utf8(output).ok()?;
        let answer = serde_json::from_str(text.strip_suffix('\n')?).ok()?;
        Some((text, answer))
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
    fn a_call_knows_the_project_its_request_names() {
        let named = reply(br#"{"tool":"place","args":{"name":"a"},"project":"/work"}"#);
        let unnamed = reply(br#"{"tool":"place","args":{"name":"a"}}"#);
        let text = |text: &str| {
            Some(Reply::Ok {
                text: text.to_owned(),
            })
        };

        assert_eq!(named.map(|(_, r)| r), text("Some(\"/work\")"));
        assert_eq!(unnamed.map(|(_, r)| r), text("None"));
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
    fn a_hook_request_runs_its_handler_and_replies_with_its_verdict() {
        let write = reply(br#"{"hook":"ToolBefore","payload":{"tool":"Write","input":{}}}"#);
        let failing = reply(br#"{"hook":"ToolBefore","payload":{"tool":"Bash","input":{}}}"#);
        let malformed = reply(br#"{"hook":"ToolBefore","payload":{"input":{}}}"#);

        assert_eq!(
            write.map(|(_, r)| r),
            Some(Reply::Verdict {
                verdict: Verdict::deny("no Write")
            })
        );
        assert_eq!(
            failing.map(|(_, r)| r),
            Some(err("invalid_args", "invalid_args no shell"))
        );
        assert!(
            matches!(malformed, Some((_, Reply::Err { ref code, .. })) if code == "invalid_args"),
            "{malformed:?}"
        );
    }

    #[test]
    fn a_run_s_steps_go_with_its_reply_however_it_ends() {
        let steps = |input: &[u8]| -> Vec<(String, Option<String>)> {
            let (_, answer) = answer(input).expect("an answer");
            let steps = answer.steps.into_iter();
            steps.map(|step| (step.name, step.content)).collect()
        };
        let walked = [
            ("open".to_owned(), None),
            ("read".to_owned(), Some("3 pages".to_owned())),
        ];

        assert_eq!(steps(br#"{"tool":"walk","args":{"name":"1"}}"#), walked);
        assert_eq!(steps(br#"{"tool":"walk","args":{"name":"?"}}"#), walked);
        assert_eq!(
            steps(br#"{"hook":"ToolBefore","payload":{"tool":"Bash","input":{}}}"#),
            [("gate".to_owned(), None)]
        );
    }

    #[test]
    fn a_reply_with_no_room_for_its_steps_goes_without_them() {
        let empty = "{\"ok\":{\"text\":\"\"}}\n".len();
        let largest = MAX_MESSAGE - empty;
        let request = format!(r#"{{"tool":"walk","args":{{"name":"{largest}"}}}}"#);

        let (text, answer) = answer(request.as_bytes()).expect("an answer");

        assert_eq!(text.len(), MAX_MESSAGE);
        assert_eq!(answer.steps, []);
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

    /// A worker that answers after 3 s.
    struct Slow;

    impl Isolation for Slow {
        fn command(
            &self,
            _: &Grants,
            _: &std::path::Path,
            _: &[&str],
        ) -> Result<std::process::Command, tack_plugin::IsolationError> {
            let mut command = std::process::Command::new("/bin/sh");
            command.args([
                "-c",
                r#"sleep 3; printf '{"ok":{"text":"late"}}\n{"verdict":{"verdict":"allow"}}\n'"#,
            ]);
            Ok(command)
        }
    }

    async fn done(_: tack_plugin::Idle, _: Cx) -> Result<tack_plugin::Nudge, Deny> {
        Ok(tack_plugin::Nudge::allow())
    }

    /// Runs `call`, returning its error message and how long it took.
    fn timed<T: std::fmt::Debug>(
        call: impl Future<Output = Result<T, incur::Error>>,
    ) -> (String, Duration) {
        let started = std::time::Instant::now();
        let result = Runtime::new().expect("runtime").block_on(call);
        let error = result.expect_err("past its limit");
        (error.message, started.elapsed())
    }

    #[test]
    fn a_declared_limit_bounds_a_tool_and_a_hook_worker() {
        let tools = [tool!(greet).limit_secs::<1>()];
        let hooks = [hook!(done).limit_secs::<1>()];
        let front = Front::new(Box::new(Slow), &Grants::default(), &tools, &hooks);

        let (tool, tool_took) = timed(async {
            let args = serde_json::json!({ "name": "x" });
            front.call("greet", args).await.result
        });
        let (hook, hook_took) = timed(async {
            let payload = serde_json::json!({});
            front.hook(HookName::Idle, payload, None).await.result
        });

        assert_eq!(tool, "worker_failed no reply within 1s");
        assert_eq!(hook, "worker_failed no reply within 1s");
        assert!(tool_took < Duration::from_secs(3), "{tool_took:?}");
        assert!(hook_took < Duration::from_secs(3), "{hook_took:?}");
    }

    #[test]
    fn without_a_declared_limit_a_call_gets_the_default() {
        let tools = [tool!(greet)];
        let hooks = [hook!(done)];
        let front = Front::new(Box::new(Slow), &Grants::default(), &tools, &hooks);

        let tool_limits: Vec<_> = front
            .grants
            .iter()
            .map(|(name, _, limit)| (*name, *limit))
            .collect();
        let hook_limits: Vec<_> = front
            .hooks
            .iter()
            .map(|(hook, _, limit)| (*hook, *limit))
            .collect();

        assert_eq!(tool_limits, [("greet", tack_plugin::DEFAULT_LIMIT)]);
        assert_eq!(hook_limits, [(HookName::Idle, tack_plugin::DEFAULT_LIMIT)]);
    }
}
