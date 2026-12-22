//! Records each tool call and hook run as a span, and `logs`, the command
//! that lists them.

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_core::{Content, Verdict};
use tack_plugin_telemetry::{Kind, Outcome, Running, Span, SpanLog, Trace, What};

use crate::hooks::{Call, Event};
use crate::install::Harness;
use crate::origin::Origin;
use crate::telemetry::Outlet;

/// How many spans `logs` lists when not told.
const DEFAULT_ROWS: usize = 50;

/// The most spans `logs` lists.
const MAX_ROWS: usize = 1000;

/// Keeps one plugin's spans.
#[derive(Clone)]
pub struct Recorder {
    plugin: &'static str,
    outlet: Outlet,
}

impl Recorder {
    pub const fn new(plugin: &'static str, outlet: Outlet) -> Self {
        Self { plugin, outlet }
    }

    /// Runs `call`, a call of the plugin's tool `tool`, and keeps its span,
    /// in the trace of the harness's call it came from.
    pub async fn tool(
        &self,
        tool: &str,
        origin: Option<&Origin>,
        call: impl Future<Output = Result<Content, incur::Error>>,
    ) -> Result<Content, incur::Error> {
        let running = Running::start(
            origin.map(|origin| trace(origin.harness, &origin.call)),
            What {
                plugin: self.plugin,
                kind: Kind::Tool,
                name: tool,
                harness: origin.map(|origin| origin.harness.as_str()),
                tool: None,
            },
        );
        let result = call.await;
        self.keep(running, || match &result {
            Ok(_) => Outcome::Ok,
            Err(error) => Outcome::Failed(error.code.clone()),
        });
        result
    }

    /// Runs `answer`, the handler of `event` from `harness`, and keeps its
    /// span in the trace of the harness's call.
    pub fn hook(
        &self,
        harness: Harness,
        event: &Event,
        answer: impl FnOnce() -> Result<Verdict, incur::Error>,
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
        let result = answer();
        self.keep(running, || match &result {
            Ok(Verdict::Allow) => Outcome::Allow,
            Ok(Verdict::Deny { .. }) => Outcome::Deny,
            Ok(Verdict::Rewrite { .. }) => Outcome::Rewrite,
            Err(error) => Outcome::Failed(error.code.clone()),
        });
        result
    }

    fn keep(&self, running: Option<Running>, outcome: impl FnOnce() -> Outcome) {
        if let Some(running) = running {
            self.outlet.keep(&running.finish(outcome()));
        }
    }
}

fn trace(harness: Harness, call: &Call) -> Trace {
    Trace::of_call(harness.as_str(), &call.session, &call.id)
}

/// The arguments of `logs`.
#[derive(Deserialize, Schema)]
struct Options {
    /// List only the spans of this trace.
    trace: Option<String>,
    /// How many of the latest spans to list; 50 when unset, 1000 at most.
    limit: Option<usize>,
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
}

impl From<Span> for Row {
    fn from(span: Span) -> Self {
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
            outcome: match span.outcome {
                Outcome::Ok => "ok".to_owned(),
                Outcome::Allow => "allow".to_owned(),
                Outcome::Deny => "deny".to_owned(),
                Outcome::Rewrite => "rewrite".to_owned(),
                Outcome::Failed(code) => code,
            },
            ms: span.duration_us / 1000,
            trace: span.trace_id.to_string(),
        }
    }
}

/// `logs` lists what the plugin ran, oldest first, with times in UTC.
pub fn command(log: SpanLog) -> Command {
    Command::new()
        .description("List what the plugin ran: tool calls and hooks, with how long each took")
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let limit = c.options.limit.unwrap_or(DEFAULT_ROWS).min(MAX_ROWS);
                let trace = c.options.trace;
                let wanted = |span: &Span| {
                    trace
                        .as_ref()
                        .is_none_or(|trace| span.trace_id.as_str() == trace)
                };
                log.last(limit, wanted)
                    .map(|spans| spans.into_iter().map(Row::from).collect())
                    .map_err(|error| {
                        incur::Error::new("logs_unreadable", format!("logs_unreadable {error}"))
                    })
            },
        )
}
