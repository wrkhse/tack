//! The plugin's hook log: one line per handler run, in
//! `$XDG_STATE_HOME/<plugin>/hooks.log` (`~/.local/state` when unset).
//! Writing it is best effort: a hook never fails because its log could not
//! be written.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tack_core::{Need, Verdict};

use super::{Event, Outcome};
use crate::install::Harness;

/// The size past which the log starts again empty, in bytes.
pub const MAX_LOG: u64 = 1024 * 1024;

/// Where one plugin's hook runs are logged.
pub struct Log {
    path: Option<PathBuf>,
}

impl Log {
    /// The log of plugin `name`, from the environment `env` reads. Without
    /// an absolute state folder or home, nothing is logged.
    pub fn locate(name: &str, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let absolute = |key| {
            env(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let state = absolute("XDG_STATE_HOME")
            .or_else(|| absolute("HOME").map(|home| home.join(".local/state")));

        Self {
            path: state.map(|state| state.join(name).join("hooks.log")),
        }
    }

    /// Appends one line for `event`'s run in `harness`.
    pub fn record(&self, harness: Harness, event: &Event, outcome: &Outcome) {
        self.append(line(harness, event, outcome, now()));
    }

    /// Appends one line for `event`'s hook, which did not run: it needs
    /// `ungranted`.
    pub fn skipped(&self, harness: Harness, event: &Event, ungranted: &[Need]) {
        self.append(skipped(harness, event, ungranted, now()));
    }

    fn append(&self, mut line: String) {
        let Some(path) = &self.path else { return };
        line.push('\n');

        if let Some(folder) = path.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let full = fs::metadata(path).is_ok_and(|meta| meta.len() >= MAX_LOG);
        let file = OpenOptions::new()
            .create(true)
            .append(!full)
            .write(true)
            .truncate(full)
            .open(path);
        if let Ok(mut file) = file {
            let _ = file.write_all(line.as_bytes());
        }
    }
}

/// One log line: the time, harness, hook, the tool when there is one, and
/// what the handler answered.
pub fn line(harness: Harness, event: &Event, outcome: &Outcome, seconds: u64) -> String {
    // A tool call names its tool, a message who wrote it.
    let tool = ["tool", "role"]
        .iter()
        .find_map(|key| event.payload.get(*key).and_then(serde_json::Value::as_str))
        .map_or_else(String::new, |tool| format!(" {tool}"));
    let kinds = match event
        .payload
        .get("kinds")
        .and_then(serde_json::Value::as_array)
    {
        Some(kinds) if !kinds.is_empty() => {
            let names: Vec<String> = kinds
                .iter()
                .map(|kind| {
                    kind.as_str()
                        .map_or_else(|| kind.to_string(), str::to_owned)
                })
                .collect();
            format!(" [{}]", names.join(","))
        }
        _ => String::new(),
    };
    let answer = match outcome {
        Ok(Verdict::Allow) => "allow".to_owned(),
        Ok(Verdict::Deny { reason }) => format!("deny: {reason}"),
        Ok(Verdict::Rewrite { .. }) => "rewrite".to_owned(),
        Err(reason) if event.hook.is_tool() => format!("failed, call denied: {reason}"),
        Err(reason) => format!("failed, event kept: {reason}"),
    };
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);

    format!(
        "{h:02}:{m:02}:{s:02} {} {}{tool}{kinds} {answer}",
        harness.as_str(),
        event.hook
    )
}

/// A log line for a hook that did not run, naming what it needs.
pub fn skipped(harness: Harness, event: &Event, ungranted: &[Need], seconds: u64) -> String {
    let ran = line(harness, event, &Ok(Verdict::allow()), seconds);
    let needs: Vec<String> = ungranted.iter().map(|need| format!("{need:?}")).collect();
    format!(
        "{} not granted: {}",
        ran.strip_suffix(" allow").unwrap_or(&ran),
        needs.join(", ")
    )
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}
