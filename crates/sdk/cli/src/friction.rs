//! Holds each finished run to the plugin's friction rules, and `friction`, the
//! command that lists what they matched.

use std::sync::Arc;

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_plugin_friction::{Entry, FrictionLog, Rule, Rules};
use tack_plugin_telemetry::{Marks, Span, SpanLog};

/// Finds one plugin's friction.
#[derive(Clone)]
pub struct Friction {
    spans: SpanLog,
    log: FrictionLog,
    rules: Arc<Rules>,
    version: Option<&'static str>,
}

impl Friction {
    /// Holds `version` of the plugin to the default rules and its `own`, and
    /// keeps what they match beside `spans`.
    pub fn new(spans: SpanLog, own: Vec<Rule>, version: Option<&'static str>) -> Self {
        Self {
            log: FrictionLog::beside(&spans),
            rules: Arc::new(Rules::new(own)),
            spans,
            version,
        }
    }

    /// Records each rule `span` matches. The span must not be logged yet, or
    /// it is counted twice. Best effort, as spans are: the call goes on.
    pub fn check(&self, span: &Span, marks: &Marks) {
        let earlier = || self.spans.recent().unwrap_or_default();
        for rule in self.rules.matched(span, marks, earlier) {
            let _ = self.log.record(rule, self.version, span);
        }
    }
}

/// The argument of `friction`.
#[derive(Deserialize, Schema)]
struct Args {
    /// The entry to show or remove.
    id: Option<String>,
}

/// The options of `friction`.
#[derive(Deserialize, Schema)]
struct Options {
    /// Remove the entry, once what it tells of is fixed.
    #[serde(default)]
    remove: bool,
}

/// One entry, as `friction` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    id: String,
    severity: String,
    count: u64,
    version: Option<String>,
    title: String,
}

/// What `friction` prints: every entry, or the write-up of one.
#[derive(Serialize)]
#[serde(untagged)]
enum Shown {
    All(Vec<Row>),
    One {
        #[serde(flatten)]
        row: Row,
        harness: Option<String>,
        body: String,
    },
}

impl From<Entry> for Row {
    fn from(entry: Entry) -> Self {
        Self {
            id: entry.id,
            severity: entry.severity.to_string(),
            count: entry.seen.count,
            version: entry.seen.version,
            title: entry.title,
        }
    }
}

/// `friction` lists the entries, oldest first; an id shows one, and `--remove`
/// deletes it.
pub fn command(log: FrictionLog) -> Command {
    Command::new()
        .description(
            "List where the plugin was hard to use, as its rules found; an id shows one entry, --remove deletes it",
        )
        .mcp(false)
        .run(
            move |c: Context<Args, Options>| -> Result<Shown, incur::Error> {
                match (c.args.id, c.options.remove) {
                    (None, false) => rows(&log),
                    (None, true) => Err(error("invalid_args", &"--remove needs an entry's id")),
                    (Some(id), false) => log
                        .entries()
                        .map_err(|failure| error("friction_unreadable", &failure))?
                        .into_iter()
                        .find(|entry| entry.id == id)
                        .map(|entry| Shown::One {
                            harness: entry.seen.harness.clone(),
                            body: entry.body.clone(),
                            row: Row::from(entry),
                        })
                        .ok_or_else(|| error("unknown_friction", &id)),
                    (Some(id), true) => {
                        let removed = log
                            .remove(&id)
                            .map_err(|failure| error("friction_unwritable", &failure))?;
                        if removed {
                            rows(&log)
                        } else {
                            Err(error("unknown_friction", &id))
                        }
                    }
                }
            },
        )
}

fn rows(log: &FrictionLog) -> Result<Shown, incur::Error> {
    log.entries()
        .map(|entries| Shown::All(entries.into_iter().map(Row::from).collect()))
        .map_err(|failure| error("friction_unreadable", &failure))
}

fn error(code: &str, reason: &dyn std::fmt::Display) -> incur::Error {
    incur::Error::new(code, format!("{code} {reason}"))
}
