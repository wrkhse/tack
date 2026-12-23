use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tack_plugin_telemetry::{Kind, Outcome, Span};

use crate::Rule;

/// How much a friction hurt, as frog ranks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// It cost real time.
    Major,
    /// A papercut.
    Minor,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Major => "major",
            Self::Minor => "minor",
        })
    }
}

/// What a rule matched, and how often: an entry's `context`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub rule: String,
    pub plugin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The tool or hook that ran.
    pub name: String,
    /// The harness tool a hook saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The code it failed with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The harness it was last seen in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    pub count: u64,
    /// In milliseconds since the Unix epoch.
    pub first_ms: u64,
    pub last_ms: u64,
}

impl Seen {
    pub(crate) fn new(rule: &Rule, version: Option<&str>, span: &Span) -> Self {
        Self {
            rule: rule.name().to_owned(),
            plugin: span.plugin.clone(),
            version: version.map(str::to_owned),
            name: span.name.clone(),
            tool: span.tool.clone(),
            code: match &span.outcome {
                Outcome::Failed(code) => Some(code.clone()),
                _ => None,
            },
            harness: span.harness.clone(),
            count: 1,
            first_ms: span.start_ms,
            last_ms: span.start_ms,
        }
    }

    /// Whether `other` is the same friction, seen again.
    pub(crate) fn is(&self, other: &Self) -> bool {
        let key = |seen: &Self| {
            [
                Some(seen.rule.clone()),
                seen.version.clone(),
                Some(seen.name.clone()),
                seen.tool.clone(),
                seen.code.clone(),
            ]
        };
        key(self) == key(other)
    }

    /// Counts `latest` as this friction, seen again.
    pub(crate) fn again(&mut self, latest: Self) {
        self.count = self.count.saturating_add(1);
        self.last_ms = self.last_ms.max(latest.last_ms);
        self.harness = latest.harness;
    }
}

/// One friction, in frog's format: a `friction.md` in a folder named by its
/// id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub severity: Severity,
    pub seen: Seen,
    /// The write-up, as Markdown.
    pub body: String,
}

impl Entry {
    /// The entry of `seen`, which `rule` matched, not yet named.
    pub(crate) fn new(rule: &Rule, kind: Kind, seen: Seen) -> Self {
        let (title, expected) = described(kind, &seen);
        let body = format!("## Expected Behavior\n\n{expected}\n\n## Current Behavior\n\n{title}.");
        Self {
            id: String::new(),
            title,
            severity: rule.severity(),
            seen,
            body,
        }
    }

    /// The entry as frog reads it. Each value is JSON on one line, which is
    /// YAML too, so it is read back without a YAML parser.
    pub(crate) fn text(&self) -> serde_json::Result<String> {
        Ok(format!(
            "---\ntitle: {}\nseverity: {}\ncontext: {}\n---\n\n{}\n",
            serde_json::to_string(&self.title)?,
            serde_json::to_string(&self.severity)?,
            serde_json::to_string(&self.seen)?,
            self.body,
        ))
    }

    /// The entry named `id` in `text`, if `text` is as `text()` writes it.
    pub(crate) fn read(id: String, text: &str) -> Option<Self> {
        let (front, body) = text.strip_prefix("---\n")?.split_once("\n---\n")?;
        let value = |key: &str| -> Option<Value> {
            let line = front
                .lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix(": "))?;
            serde_json::from_str(line).ok()
        };
        Some(Self {
            id,
            title: value("title")?.as_str()?.to_owned(),
            severity: serde_json::from_value(value("severity")?).ok()?,
            seen: serde_json::from_value(value("context")?).ok()?,
            body: body.trim().to_owned(),
        })
    }
}

/// A title for `seen`, and what should have happened instead.
fn described(kind: Kind, seen: &Seen) -> (String, String) {
    let name = code(&seen.name);
    let on = seen
        .tool
        .as_ref()
        .map_or_else(String::new, |tool| format!(" on {}", code(tool)));
    let failure = seen.code.as_deref().map_or_else(String::new, code);
    match (seen.rule.as_str(), kind) {
        ("plugin-fault", _) => (
            format!("{name}{on} failed with {failure}"),
            format!("{name} answers, or says what the caller can change."),
        ),
        ("rejected-arguments", _) => (
            format!("{name} was called with arguments that do not fit its schema"),
            format!("The description and schema of {name} make its arguments clear."),
        ),
        ("recurring-deny", _) => (
            format!("{name}{on} keeps denying for the same reason in one session"),
            "The first deny tells the agent what to do instead.".to_owned(),
        ),
        ("repeated-calls", _) => (
            format!("{name} keeps being called with the same arguments in one session"),
            format!("One call to {name} tells the agent what it needs."),
        ),
        (rule, _) => (
            format!("{name}{on} matched {}", code(rule)),
            format!("{name} does not match {}.", code(rule)),
        ),
    }
}

/// `name` as inline code. A harness chooses its tools' names, so one cannot
/// end the code or the line.
fn code(name: &str) -> String {
    let safe: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '`')
        .collect();
    format!("`{safe}`")
}
