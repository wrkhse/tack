use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Entry, Seen, Severity};

/// The rule an entry of a report names.
pub const REPORTED: &str = "reported";

/// A friction someone noticed, in their own words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub title: String,
    pub expected: String,
    pub actual: String,
    /// The tool or hook it is about; the plugin as a whole when `None`.
    pub about: Option<String>,
    pub severity: Severity,
    /// The harness it was noticed in.
    pub harness: Option<String>,
}

impl Report {
    /// The entry of this report on `version` of `plugin`, not yet named.
    pub(crate) fn entry(self, plugin: &str, version: Option<&str>) -> Entry {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        Entry {
            id: String::new(),
            title: printable(&self.title, false),
            severity: self.severity,
            seen: Seen {
                rule: REPORTED.to_owned(),
                plugin: plugin.to_owned(),
                version: version.map(str::to_owned),
                name: self
                    .about
                    .map_or_else(|| plugin.to_owned(), |name| printable(&name, false)),
                tool: None,
                code: None,
                harness: self.harness,
                count: 1,
                first_ms: now,
                last_ms: now,
            },
            body: format!(
                "## Expected Behavior\n\n{}\n\n## Current Behavior\n\n{}",
                printable(&self.expected, true),
                printable(&self.actual, true),
            ),
        }
    }
}

/// `text` without the control characters a terminal would obey. Line breaks
/// stay when `lines` is set, and are spaces otherwise.
fn printable(text: &str, lines: bool) -> String {
    text.trim()
        .chars()
        .filter_map(|c| match c {
            '\n' | '\t' if lines => Some(c),
            '\n' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}
