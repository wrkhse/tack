use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Id, Trace};

/// The longest name a span keeps, in characters: a harness's tool name is
/// the harness's to choose.
pub const MAX_NAME: usize = 128;

/// What kind of thing ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// One of the plugin's tools.
    Tool,
    /// One of the plugin's hook handlers.
    Hook,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The tool replied.
    Ok,
    /// The hook let the event go on.
    Allow,
    /// The hook refused it. Its reason is not kept: it can quote the call.
    Deny,
    /// The hook changed it.
    Rewrite,
    /// The hook added to it.
    Annotate,
    /// The run failed or was refused, with this code.
    Failed(String),
}

impl Kind {
    /// The kind as the log writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Hook => "hook",
        }
    }
}

impl Outcome {
    /// The outcome in one word: a failure's is its code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Ok => "ok",
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Rewrite => "rewrite",
            Self::Annotate => "annotate",
            Self::Failed(code) => code,
        }
    }
}

/// What is about to run.
#[derive(Clone, Copy, Debug)]
pub struct What<'a> {
    /// The plugin it belongs to.
    pub plugin: &'a str,
    /// Whether it is a tool or a hook.
    pub kind: Kind,
    /// The tool's or the hook's name.
    pub name: &'a str,
    /// The harness that raised the event.
    pub harness: Option<&'a str>,
    /// The harness tool a tool hook saw.
    pub tool: Option<&'a str>,
}

/// One finished run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub trace_id: Id,
    pub span_id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Id>,
    pub plugin: String,
    pub kind: Kind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// When it began, in milliseconds since the Unix epoch.
    pub start_ms: u64,
    pub duration_us: u64,
    pub outcome: Outcome,
    /// The names of the friction rules it matched.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub friction: Vec<String>,
}

/// A run that has not finished.
#[derive(Debug)]
pub struct Running {
    span: Span,
    began: Instant,
}

impl Running {
    /// Starts the clock on `what`, in `trace` or else a new one. `None`
    /// when the system gives no randomness to name the span with.
    #[must_use]
    pub fn start(trace: Option<Trace>, what: What<'_>) -> Option<Self> {
        let trace = match trace {
            Some(trace) => trace,
            None => Trace::new_root()?,
        };
        let start_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });

        Some(Self {
            span: Span {
                trace_id: trace.id,
                span_id: Id::random::<8>()?,
                parent_id: trace.parent,
                plugin: clipped(what.plugin),
                kind: what.kind,
                name: clipped(what.name),
                harness: what.harness.map(clipped),
                tool: what.tool.map(clipped),
                start_ms,
                duration_us: 0,
                outcome: Outcome::Ok,
                friction: Vec::new(),
            },
            began: Instant::now(),
        })
    }

    /// The span, now that the run ended with `outcome`.
    #[must_use]
    pub fn finish(self, outcome: Outcome) -> Span {
        Span {
            duration_us: u64::try_from(self.began.elapsed().as_micros()).unwrap_or(u64::MAX),
            outcome,
            ..self.span
        }
    }
}

fn clipped(name: &str) -> String {
    name.chars().take(MAX_NAME).collect()
}

#[cfg(test)]
mod tests {
    use super::{Kind, MAX_NAME, Outcome, Running, What};
    use crate::Trace;

    fn what(tool: &str) -> What<'_> {
        What {
            plugin: "p",
            kind: Kind::Hook,
            name: "ToolBefore",
            harness: Some("pi"),
            tool: Some(tool),
        }
    }

    #[test]
    fn a_span_keeps_its_call_s_trace_and_measures_the_run() {
        let trace = Trace::of_call("pi", "", "1");
        let running = Running::start(Some(trace.clone()), what("write")).expect("randomness");
        std::thread::sleep(std::time::Duration::from_millis(5));

        let span = running.finish(Outcome::Failed("fs_denied".to_owned()));

        assert_eq!(
            (&span.trace_id, &span.parent_id),
            (&trace.id, &trace.parent)
        );
        assert!(span.duration_us >= 5_000, "{span:?}");
        assert!(span.start_ms > 1_700_000_000_000, "{span:?}");
        assert_eq!(span.outcome, Outcome::Failed("fs_denied".to_owned()));
    }

    #[test]
    fn a_long_tool_name_is_clipped() {
        let long = "é".repeat(MAX_NAME * 2);

        let span = Running::start(None, what(&long)).map(|run| run.finish(Outcome::Allow));

        assert_eq!(
            span.and_then(|span| span.tool)
                .map(|tool| tool.chars().count()),
            Some(MAX_NAME)
        );
    }
}
