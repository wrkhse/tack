//! Holds each finished run to the plugin's friction rules; `friction_log`, the
//! tool an agent reports friction with; and `friction`, the command that lists
//! both.

use std::future;
use std::sync::Arc;

use incur::mcp::{Annotations, Tool};
use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_core::Content;
use tack_plugin_friction::{Entry, FrictionLog, MAX_ENTRIES, Report, Rule, Rules, Severity};
use tack_plugin_telemetry::{Marks, Span, SpanLog};

use crate::origin::Origin;
use crate::spans::Recorder;

/// The tool every plugin has, for friction no rule finds.
pub const FRICTION_LOG: &str = "friction_log";

/// The longest title or tool name a report takes, in characters.
const MAX_TITLE: usize = 200;

/// The longest account of what was expected, or of what happened.
const MAX_TEXT: usize = 4000;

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

    /// Records each rule `span` matches, and returns their names. The span must
    /// not be logged yet, or it is counted twice. Best effort, as spans are:
    /// the call goes on.
    pub fn check(&self, span: &Span, marks: &Marks) -> Vec<String> {
        let earlier = || self.spans.recent().unwrap_or_default();
        self.rules
            .matched(span, marks, earlier)
            .map(|rule| {
                let _ = self.log.record(rule, self.version, span);
                rule.name().to_owned()
            })
            .collect()
    }
}

/// The arguments of `friction_log`.
#[derive(Deserialize, Serialize, Schema)]
struct Noticed {
    /// The problem in one line; the same title again is counted, not repeated.
    title: String,
    /// What you expected.
    expected: String,
    /// What happened instead.
    actual: String,
    /// The tool it is about.
    tool: Option<String>,
    /// It cost real time, rather than being a papercut.
    #[serde(default)]
    major: bool,
}

impl Noticed {
    /// Why this is no report: a text that is blank or too long.
    fn refused(&self) -> Option<incur::Error> {
        let tool = self.tool.as_ref().map(|tool| ("tool", tool, MAX_TITLE));
        [
            ("title", &self.title, MAX_TITLE),
            ("expected", &self.expected, MAX_TEXT),
            ("actual", &self.actual, MAX_TEXT),
        ]
        .into_iter()
        .chain(tool)
        .find_map(|(name, text, most)| {
            if text.trim().is_empty() {
                Some(error("invalid_args", &format!("{name} is empty")))
            } else if text.chars().nth(most).is_some() {
                let reason = format!("{name} is over {most} characters");
                Some(error("invalid_args", &reason))
            } else {
                None
            }
        })
    }

    fn report(self, harness: Option<&str>) -> Report {
        Report {
            title: self.title,
            expected: self.expected,
            actual: self.actual,
            about: self.tool,
            severity: if self.major {
                Severity::Major
            } else {
                Severity::Minor
            },
            harness: harness.map(str::to_owned),
        }
    }
}

/// `friction_log` keeps what an agent noticed in `log`, for `version` of
/// `plugin`. It runs here rather than in a worker, whose sandbox cannot write
/// the plugin's state folder.
pub fn tool(
    log: FrictionLog,
    recorder: Recorder,
    plugin: &'static str,
    version: Option<&'static str>,
) -> Command {
    Command::new()
        .description(
            "Report where this plugin was hard to use: an unclear description, a confusing result, a missing option. Give no file content or secrets",
        )
        .mcp(Tool::new().name(FRICTION_LOG).annotations(Annotations {
            destructive_hint: Some(false),
            open_world_hint: Some(false),
            ..Annotations::default()
        }))
        .run(move |c: Context<(), Noticed>| {
            let (log, recorder) = (log.clone(), recorder.clone());
            async move {
                let origin = Origin::running(c.meta);
                let harness = origin.as_ref().map(|origin| origin.harness.as_str());
                let args = serde_json::to_value(&c.options)
                    .map_err(|failure| error("invalid_args", &failure))?;
                recorder
                    .tool(FRICTION_LOG, origin.as_ref(), args, |_| {
                        future::ready(keep(&log, c.options, harness, plugin, version).into())
                    })
                    .await
                    .map(|content| content.as_text().to_owned())
            }
        })
}

fn keep(
    log: &FrictionLog,
    noticed: Noticed,
    harness: Option<&str>,
    plugin: &str,
    version: Option<&str>,
) -> Result<Content, incur::Error> {
    if let Some(refused) = noticed.refused() {
        return Err(refused);
    }
    let id = log
        .report(noticed.report(harness), plugin, version)
        .map_err(|failure| error("friction_unwritable", &failure))?
        .ok_or_else(|| {
            let reason = format!("{MAX_ENTRIES} entries are kept: the user can remove some");
            error("friction_full", &reason)
        })?;
    Ok(Content::text(format!("kept as {id}")))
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
            "List where the plugin was hard to use, as its rules and agents found; an id shows one entry, --remove deletes it",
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
