//! Records each tool call and hook run as a span, and `logs`, the command
//! that lists them.

use std::sync::Arc;

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_core::{Content, HookName, Verdict};
use tack_plugin::Refused;
use tack_plugin_telemetry::{
    Kind, MAX_STEPS, Marked, Marker, Marks, Outcome, Running, SpanLog, Step, Trace, What,
};

use crate::friction::Friction;
use crate::hooks::{Call, Event};
use crate::install::Harness;
use crate::origin::Origin;
use crate::telemetry::Outlet;
use crate::worker::Ran;

/// How many spans `logs` lists when not told.
const DEFAULT_ROWS: usize = 50;

/// The most spans `logs` lists.
const MAX_ROWS: usize = 1000;

/// Keeps one plugin's spans.
#[derive(Clone)]
pub struct Recorder {
    plugin: &'static str,
    outlet: Outlet,
    friction: Friction,
}

impl Recorder {
    pub const fn new(plugin: &'static str, outlet: Outlet, friction: Friction) -> Self {
        Self {
            plugin,
            outlet,
            friction,
        }
    }

    /// Keeps a span of each call whose arguments the tool's schema refused.
    pub fn refused(&self) -> Refused {
        let recorder = self.clone();
        Arc::new(move |tool, meta| {
            let origin = Origin::running(meta);
            let marks = recorder.outlet.marker().map_or_default(|marker| {
                let call = origin.as_ref().map(|origin| (origin.harness, &origin.call));
                marks(&marker, call, None)
            });
            let running = recorder.start(tool, origin.as_ref());
            recorder.keep(running, &marks, Vec::new(), || {
                Outcome::Failed("args_rejected".to_owned())
            });
        })
    }

    /// Starts the span of a call of the plugin's tool `tool`.
    fn start(&self, tool: &str, origin: Option<&Origin>) -> Option<Running> {
        Running::start(
            origin.map(|origin| trace(origin.harness, &origin.call)),
            What {
                plugin: self.plugin,
                kind: Kind::Tool,
                name: tool,
                harness: origin.map(|origin| origin.harness.as_str()),
                tool: None,
            },
        )
    }

    /// Runs `call` with `args`, a call of the plugin's tool `tool`, and keeps
    /// its span and its steps', in the trace of the harness's call it came
    /// from.
    pub async fn tool<Fut: Future<Output = Ran<Content>>>(
        &self,
        tool: &str,
        origin: Option<&Origin>,
        args: Value,
        call: impl FnOnce(Value) -> Fut,
    ) -> Result<Content, incur::Error> {
        let marks = self.outlet.marker().map_or_default(|marker| {
            let call = origin.map(|origin| (origin.harness, &origin.call));
            marks(&marker, call, Some(&args))
        });
        let running = self.start(tool, origin);
        let Ran { result, steps } = call(args).await;
        self.keep(running, &marks, steps, || match &result {
            Ok(_) => Outcome::Ok,
            Err(error) => Outcome::Failed(error.code.clone()),
        });
        result
    }

    /// Runs `answer`, the handler of `event` from `harness`, and keeps its
    /// span and its steps' in the trace of the harness's call.
    pub fn hook(
        &self,
        harness: Harness,
        event: &Event,
        answer: impl FnOnce() -> Ran<Verdict>,
    ) -> Result<Verdict, incur::Error> {
        let running = Running::start(
            event.call.as_ref().map(|call| trace(harness, call)),
            What {
                plugin: self.plugin,
                kind: Kind::Hook,
                name: event.hook.as_str(),
                harness: Some(harness.as_str()),
                tool: event.payload.get("tool").and_then(Value::as_str),
            },
        );
        let Ran { result, steps } = answer();
        let marks = self.outlet.marker().map_or_default(|marker| Marks {
            reason: match &result {
                Ok(Verdict::Deny { reason }) => Some(marker.reason(reason)),
                _ => None,
            },
            ..marks(
                &marker,
                event.call.as_ref().map(|call| (harness, call)),
                event.payload.get("input"),
            )
        });
        self.keep(running, &marks, steps, || match &result {
            Ok(Verdict::Allow) => Outcome::Allow,
            Ok(Verdict::Deny { .. }) => Outcome::Deny,
            Ok(Verdict::Rewrite { .. }) => Outcome::Rewrite,
            Ok(Verdict::Annotate { .. }) => Outcome::Annotate,
            Err(error) => Outcome::Failed(error.code.clone()),
        });
        result
    }

    /// Keeps the span of a run that ended, and one for each of its `steps`,
    /// which a worker sent and so are held to the limits here.
    fn keep(
        &self,
        running: Option<Running>,
        marks: &Marks,
        steps: Vec<Step>,
        outcome: impl FnOnce() -> Outcome,
    ) {
        if let Some(running) = running {
            let mut span = running.finish(outcome());
            span.friction = self.friction.check(&span, marks);
            let steps: Vec<_> = steps
                .into_iter()
                .take(MAX_STEPS)
                .filter_map(|step| span.step(step))
                .collect();
            self.outlet.keep(&span, marks, &steps);
        }
    }
}

fn marks(marker: &Marker, call: Option<(Harness, &Call)>, input: Option<&Value>) -> Marks {
    Marks {
        session: call.map(|(harness, call)| marker.session(harness.as_str(), &call.session)),
        input: input.map(|input| marker.input(input)),
        reason: None,
    }
}

fn trace(harness: Harness, call: &Call) -> Trace {
    Trace::of_call(harness.as_str(), &call.session, &call.id)
}

/// The arguments of `logs`.
#[derive(Deserialize, Schema)]
struct Options {
    /// List only the spans of this trace, with what the plugin said of each.
    trace: Option<String>,
    /// List only the runs of this hook, such as `ToolBefore`.
    hook: Option<String>,
    /// List only the spans that ended this way: ok, allow, deny, rewrite,
    /// annotate or a failure's code.
    outcome: Option<String>,
    /// List only the spans of this session: the harness's id for it, or the
    /// session a row shows.
    session: Option<String>,
    /// How many of the latest spans to list; 50 when unset, 1000 at most.
    limit: Option<usize>,
}

/// The spans `logs` was asked for: those every given option accepts.
struct Wanted {
    trace: Option<String>,
    hook: Option<HookName>,
    outcome: Option<String>,
    /// The marks the session may have: the one given, and its mark in each
    /// harness.
    session: Option<Vec<String>>,
}

impl Wanted {
    fn new(options: Options, log: &SpanLog) -> Result<Self, incur::Error> {
        let hook = options
            .hook
            .map(|name| HookName::parse(&name).ok_or_else(|| unknown_hook(&name)))
            .transpose()?;
        let session = options.session.map(|session| {
            let marker = log.marker();
            let marks = marker.iter().flat_map(|marker| {
                Harness::ALL.map(|harness| {
                    let mark = marker.session(harness.as_str(), &session);
                    mark.as_str().to_owned()
                })
            });
            marks.chain([session.clone()]).collect()
        });
        Ok(Self {
            trace: options.trace,
            hook,
            outcome: options.outcome,
            session,
        })
    }

    fn accepts(&self, run: &Marked) -> bool {
        let span = &run.span;
        self.trace
            .as_ref()
            .is_none_or(|trace| span.trace_id.as_str() == trace)
            && self
                .hook
                .is_none_or(|hook| span.kind == Kind::Hook && span.name == hook.as_str())
            && self
                .outcome
                .as_ref()
                .is_none_or(|outcome| span.outcome.as_str() == outcome)
            && self.session.as_ref().is_none_or(|marks| {
                run.marks
                    .session
                    .as_ref()
                    .is_some_and(|own| marks.iter().any(|mark| mark == own.as_str()))
            })
    }
}

fn unknown_hook(name: &str) -> incur::Error {
    let known = HookName::ALL.map(HookName::as_str).join(", ");
    incur::Error::new(
        "invalid_args",
        format!("invalid_args no hook {name}: one of {known}"),
    )
}

/// One span, as `logs` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    time: String,
    ran: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    harness: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
    outcome: String,
    ms: u64,
    trace: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<String>,
}

impl From<Marked> for Row {
    fn from(Marked { span, marks }: Marked) -> Self {
        let seconds = span.start_ms / 1000;
        Self {
            time: format!(
                "{:02}:{:02}:{:02}",
                seconds / 3600 % 24,
                seconds / 60 % 60,
                seconds % 60
            ),
            ran: span.name,
            harness: span.harness,
            tool: span.tool,
            outcome: span.outcome.as_str().to_owned(),
            ms: span.duration_us / 1000,
            trace: span.trace_id.to_string(),
            session: marks.session.map(|session| session.as_str().to_owned()),
            content: span.content,
        }
    }
}

/// `logs` lists what the plugin ran, oldest first, with times in UTC.
pub fn command(log: SpanLog) -> Command {
    Command::new()
        .description(
            "List what the plugin ran: tool calls, hooks and their steps, with how long each took",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let limit = c.options.limit.unwrap_or(DEFAULT_ROWS).min(MAX_ROWS);
                let wanted = Wanted::new(c.options, &log)?;
                // Content is long: only one trace's is worth listing.
                let content = |row: Row| Row {
                    content: row.content.filter(|_| wanted.trace.is_some()),
                    ..row
                };
                log.last_marked(limit, |run| wanted.accepts(run))
                    .map(|runs| runs.into_iter().map(Row::from).map(content).collect())
                    .map_err(|error| {
                        incur::Error::new("logs_unreadable", format!("logs_unreadable {error}"))
                    })
            },
        )
}
