//! The front sends each call to a worker it starts through the plugin's
//! isolation; the worker runs the tool and replies.
//!
//! One worker per call, over its stdio: one request line in, one reply line
//! out, each at most `MAX_MESSAGE` bytes, and at most `MAX_WORKERS` at once.
//! A call settles on the reply, on the worker closing its output, and on
//! its tool's or hook's limit, `DEFAULT_LIMIT` unless it declares one. At
//! the limit the worker cancels the handler, gives it `GRACE` to finish and
//! replies `deadline_passed`; a worker still silent then is killed.
//!
//! A task has a worker of its own, which runs until the task ends. Its input
//! stays open: closing it, as the front's own end does, asks the task to stop.

use std::io::{self, BufRead, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_core::{Content, Deny, Grants, HookName, Verdict};
use tack_plugin::{
    Call, CallError, Cx, Failure, Forward, HookHandler, Isolation, Pending, Stop, Task, Tool,
};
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

/// How long a handler past its limit has to finish.
const GRACE: Duration = Duration::from_secs(1);

/// How long a task asked to stop has to finish.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// One call for a worker, and the folder its session works in.
#[derive(Debug, Serialize, Deserialize)]
struct Request {
    #[serde(flatten)]
    run: Run,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<PathBuf>,
    /// How long the run may take, in milliseconds; a task has no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limit_ms: Option<u64>,
}

impl Request {
    fn new(run: Run, project: Option<PathBuf>) -> Self {
        Self {
            run,
            // A path that is not UTF-8 has no JSON form.
            project: project.filter(|path| path.to_str().is_some()),
            limit_ms: None,
        }
    }

    fn within(self, limit: Duration) -> Self {
        Self {
            limit_ms: u64::try_from(limit.as_millis()).ok(),
            ..self
        }
    }

    fn line(&self) -> Result<Vec<u8>, incur::Error> {
        let mut line = serde_json::to_vec(self).map_err(|error| failed(&error))?;
        line.push(b'\n');
        if line.len() > MAX_MESSAGE {
            return Err(failed(&format!("request over {MAX_MESSAGE} bytes")));
        }
        Ok(line)
    }
}

/// What a worker runs: a tool with its arguments, a hook with its payload, or
/// a task by its place in the plugin's.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum Run {
    Tool { tool: String, args: Value },
    Hook { hook: HookName, payload: Value },
    Task { task: usize },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Ok { text: String },
    Verdict { verdict: Verdict },
    Err { code: String, message: String },
}

impl Reply {
    fn failed(code: &str, reason: impl std::fmt::Display) -> Self {
        Self::Err {
            code: code.to_owned(),
            message: format!("{code} {reason}"),
        }
    }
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
    isolation: Arc<dyn Isolation>,
    /// The grants each tool's worker gets, and how long it may take, by
    /// tool name.
    grants: Vec<(&'static str, Grants, Duration)>,
    /// The same for each hook.
    hooks: Vec<(HookName, Grants, Duration)>,
    workers: Semaphore,
}

impl Front {
    pub fn new(
        isolation: Arc<dyn Isolation>,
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
        isolation: Arc<dyn Isolation>,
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
            self.send(grants, *limit, request).await,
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
            self.send(grants, *limit, request).await,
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
        request: Request,
    ) -> Result<Answer, incur::Error> {
        let late = |_| failed(&format!("no reply within {}s", limit.as_secs()));
        let began = Instant::now();
        let _turn = tokio::time::timeout(limit, self.workers.acquire())
            .await
            .map_err(late)?
            .map_err(|error| failed(&error))?;

        let left = limit.saturating_sub(began.elapsed());
        let line = request.within(left).line()?;
        let child = start(command(&*self.isolation, grants)?)?;
        tokio::time::timeout(left.saturating_add(GRACE), exchange(child, &line))
            .await
            .map_err(late)?
    }
}

/// Runs the task at `place` in a worker confined to `grants` until it ends,
/// or until `stop` is asked for and it has had `STOP_GRACE` to finish.
pub async fn work(
    isolation: &dyn Isolation,
    grants: &Grants,
    place: usize,
    stop: &Stop,
) -> Result<(), Failure> {
    let failure = |error: incur::Error| Failure::named(error.code, error.message);
    let line = Request::new(Run::Task { task: place }, None)
        .line()
        .map_err(failure)?;
    let mut command = command(isolation, grants).map_err(failure)?;
    // A terminal's Ctrl-C reaches the daemon alone, which then asks the task to
    // stop.
    command.process_group(0);
    let mut child = start(command).map_err(failure)?;

    let mut stdin = child.stdin.take();
    if let Some(stdin) = &mut stdin {
        // A worker that exits before reading is reported by its status.
        let _ = stdin.write_all(&line).await;
    }
    let mut reply = Box::pin(reply_of(child));
    let answer = tokio::select! {
        answer = &mut reply => answer,
        () = stop.wait() => {
            drop(stdin.take());
            // The worker allows `STOP_GRACE`; one silent past it is killed.
            tokio::time::timeout(STOP_GRACE.saturating_add(GRACE), reply)
                .await
                .map_err(|_| Failure::new("worker_failed", "the task did not stop"))?
        }
    };

    match answer.map_err(failure)?.reply {
        Reply::Ok { .. } => Ok(()),
        Reply::Verdict { .. } => Err(failure(failed(&"a task replied with a verdict"))),
        Reply::Err { code, message } => Err(Failure::named(code, message)),
    }
}

/// The command that starts this binary as a worker confined to `grants`.
fn command(
    isolation: &dyn Isolation,
    grants: &Grants,
) -> Result<std::process::Command, incur::Error> {
    let worker = std::env::current_exe().map_err(|error| failed(&error))?;
    isolation
        .command(grants, &worker, &[WORKER_FLAG])
        .map_err(|error| incur::Error::new(error.code(), error.to_string()))
}

fn start(command: std::process::Command) -> Result<Child, incur::Error> {
    Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| incur::Error::new("worker_spawn", format!("worker_spawn {error}")))
}

/// Sends `line`, closes the worker's input, and reads its reply to the end.
async fn exchange(mut child: Child, line: &[u8]) -> Result<Answer, incur::Error> {
    if let Some(mut stdin) = child.stdin.take() {
        // A worker that exits before reading is reported by its status below.
        let _ = stdin.write_all(line).await;
    }
    reply_of(child).await
}

/// Reads the worker's reply to the end of its output, then its status.
async fn reply_of(mut child: Child) -> Result<Answer, incur::Error> {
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

/// The worker's half: reads one request from `input`, runs its tool, hook or
/// task, and writes one reply to `output`.
///
/// `ended` returns once nothing more comes after the request, which cancels a
/// task. It runs on a thread of its own, after `input` is dropped.
///
/// # Errors
///
/// The error writing the reply; every other failure is the reply.
pub fn serve(
    tools: &[Tool],
    hooks: &[HookHandler],
    tasks: &[Task],
    input: impl BufRead,
    ended: impl FnOnce() + Send + 'static,
    mut output: impl Write,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let steps = Steps::default();
    let reply = match read_request(input) {
        Ok(Request {
            run: Run::Task { task },
            ..
        }) => perform(tasks, task, ended, &runtime),
        Ok(request) => reply(tools, hooks, request, &steps, &runtime),
        Err(reason) => Reply::failed("bad_request", reason),
    };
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
    request: Request,
    steps: &Steps,
    runtime: &Runtime,
) -> Reply {
    let mut cx = Cx::of(Call {
        project: request.project,
    })
    .keeping(steps);
    if let Some(limit) = request.limit_ms {
        cx = cx.within(Duration::from_millis(limit));
    }

    match request.run {
        Run::Tool { tool, args } => run(tools, &tool, args, &cx, runtime),
        Run::Hook { hook, payload } => answer(hooks, hook, payload, &cx, runtime),
        Run::Task { task } => unknown_task(task),
    }
}

fn unknown_task(place: usize) -> Reply {
    Reply::failed("unknown_task", place)
}

/// Runs the task at `place` until it ends, or until `ended` returns and the task
/// has had `STOP_GRACE` to finish.
fn perform(
    tasks: &[Task],
    place: usize,
    ended: impl FnOnce() + Send + 'static,
    runtime: &Runtime,
) -> Reply {
    let Some(task) = tasks.get(place) else {
        return unknown_task(place);
    };
    let stop = Stop::default();
    let asked = stop.clone();
    let watch = std::thread::Builder::new().spawn(move || {
        ended();
        asked.now();
    });
    if let Err(error) = watch {
        return Reply::failed("worker_failed", error);
    }

    let cx = Cx::of(Call::default()).stopped_by(&stop);
    let result = runtime.block_on(async {
        let mut run = task.call(cx.clone());
        tokio::select! {
            biased;
            result = &mut run => result,
            () = cx.cancelled() => tokio::time::timeout(STOP_GRACE, run)
                .await
                .unwrap_or(Err(Deny::Cancelled)),
        }
    });
    match result {
        Ok(()) => Reply::Ok {
            text: String::new(),
        },
        Err(deny) => Reply::Err {
            code: deny.code().to_owned(),
            message: deny.to_string(),
        },
    }
}

/// Runs `call` until it ends, or until its deadline passes and it has had
/// `GRACE` to finish: whatever it returns then, it failed.
fn settle<T>(
    call: impl FnOnce(Cx) -> Pending<Result<T, CallError>>,
    cx: &Cx,
    runtime: &Runtime,
    reply: impl FnOnce(T) -> Reply,
) -> Reply {
    let result = runtime.block_on(async {
        let mut run = call(cx.clone());
        tokio::select! {
            biased;
            result = &mut run => Some(result),
            () = cx.cancelled() => {
                let _ = tokio::time::timeout(GRACE, run).await;
                None
            }
        }
    });
    match result {
        Some(result) if !cx.is_cancelled() => match result {
            Ok(value) => reply(value),
            Err(error) => Reply::Err {
                code: error.code().to_owned(),
                message: error.to_string(),
            },
        },
        _ => Reply::failed("deadline_passed", "the call did not end in time"),
    }
}

fn answer(
    hooks: &[HookHandler],
    hook: HookName,
    payload: Value,
    cx: &Cx,
    runtime: &Runtime,
) -> Reply {
    let Some(handler) = hooks.iter().find(|handler| handler.hook() == hook) else {
        return Reply::failed("unknown_hook", hook);
    };
    if !handler.reaches(&payload) {
        return Reply::Verdict {
            verdict: Verdict::allow(),
        };
    }
    settle(
        |cx| handler.call(payload, cx),
        cx,
        runtime,
        |verdict| Reply::Verdict { verdict },
    )
}

fn run(tools: &[Tool], name: &str, args: Value, cx: &Cx, runtime: &Runtime) -> Reply {
    let Some(tool) = tools.iter().find(|tool| tool.name() == name) else {
        return Reply::failed("unknown_tool", name);
    };
    settle(
        |cx| tool.call(args, cx),
        cx,
        runtime,
        |content| Reply::Ok {
            text: content.as_text().to_owned(),
        },
    )
}

#[cfg(test)]
mod tests {
    use incur::Schema;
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

    /// Sleeps past any limit, or blocks its thread for as long.
    #[handler]
    async fn dawdle(args: Greet, cx: Cx) -> Result<Content, Deny> {
        if args.name == "blocks" {
            std::thread::sleep(Duration::from_millis(50));
        } else {
            // The deadline ends the sleep, and is the failure whatever this
            // returns.
            let _ = cx.sleep(Duration::from_secs(60)).await;
        }
        Ok(Content::text("done"))
    }

    async fn once(_: Cx) -> Result<(), Deny> {
        Ok(())
    }

    async fn until_stopped(cx: Cx) -> Result<(), Deny> {
        cx.sleep(Duration::from_secs(60)).await
    }

    /// The reply `serve` writes for `input`.
    fn reply(input: &[u8]) -> Option<(String, Reply)> {
        answer(input).map(|(text, answer)| (text, answer.reply))
    }

    fn answer(input: &[u8]) -> Option<(String, Answer)> {
        let mut output = Vec::new();
        serve(
            &[
                tool!(greet),
                tool!(place),
                tool!(refuse),
                tool!(walk),
                tool!(dawdle),
            ],
            &[hook!(gate)],
            &[Task::new(once), Task::new(until_stopped)],
            input,
            || (),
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
    fn a_run_past_its_limit_failed_whatever_it_returns() {
        let late = err(
            "deadline_passed",
            "deadline_passed the call did not end in time",
        );
        let began = Instant::now();

        for name in ["sleeps", "blocks"] {
            let request =
                format!(r#"{{"tool":"dawdle","args":{{"name":"{name}"}},"limit_ms":10}}"#);
            assert_eq!(
                reply(request.as_bytes()).map(|(_, r)| r).as_ref(),
                Some(&late),
                "{name}"
            );
        }
        let in_time = reply(br#"{"tool":"dawdle","args":{"name":"blocks"},"limit_ms":60000}"#);

        assert!(
            matches!(in_time, Some((_, Reply::Ok { .. }))),
            "{in_time:?}"
        );
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_task_replies_when_it_ends_or_its_input_does() {
        let once = reply(b"{\"task\":0}\n").map(|(_, r)| r);
        let stopped = reply(b"{\"task\":1}\n").map(|(_, r)| r);
        let unknown = reply(b"{\"task\":2}\n").map(|(_, r)| r);

        assert_eq!(
            once,
            Some(Reply::Ok {
                text: String::new()
            })
        );
        assert_eq!(stopped, Some(err("cancelled", "cancelled")));
        assert_eq!(unknown, Some(err("unknown_task", "unknown_task 2")));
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
        let front = Front::new(Arc::new(Slow), &Grants::default(), &tools, &hooks);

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
        let front = Front::new(Arc::new(Slow), &Grants::default(), &tools, &hooks);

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
