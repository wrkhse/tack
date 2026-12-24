//! `<plugin> --tack-hook <harness>`: the native plugin runs it for each event
//! a hook of the plugin answers. It reads the event on standard input, runs
//! the hook's handler in a worker with no grants, and writes the verdict in
//! the harness's terms on standard output.
//!
//! Claude Code and Codex send their own hook input and read their own hook
//! output; `OpenCode` and Pi's generated scripts send `{"hook", "payload"}`
//! and read tack's verdict. A handler that fails denies a tool hook's call,
//! keeps an event hook's event, and is logged either way.

mod command;
pub mod kinds;
mod log;

use std::ffi::OsStr;
use std::io::{self, BufRead, Read, Write};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::Value;
use tack_core::{Grants, HookName, Need, ToolKind, Verdict};
use tack_plugin::{Built, Plugin};
use tack_plugin_grants::GrantsFile;
use tack_plugin_telemetry::{SpanLog, state_dir};

use crate::ServeError;
use crate::friction::Friction;
use crate::install::Harness;
use crate::manifest::HookInfo;
use crate::spans::Recorder;
use crate::telemetry::Outlet;
use crate::worker::{Front, MAX_MESSAGE, Ran};

pub use command::event_names;
pub use log::{Log, MAX_LOG};

/// The argument that starts the plugin binary as a hook: `--tack-hook claude`.
pub const HOOK_FLAG: &str = "--tack-hook";

/// One event, as tack's hooks see it.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Event {
    pub hook: HookName,
    pub payload: Value,
    /// The tool call it is about, when the harness names one.
    #[serde(default)]
    pub call: Option<Call>,
}

/// A tool call, by the ids its harness gave it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Call {
    pub session: String,
    pub id: String,
}

/// Runs the hook the event on standard input names, for `harness`. Claude
/// Code's and Codex's commands name the hook after the harness, since one of
/// their events can raise more than one hook.
///
/// # Errors
///
/// `ServeError` when the definition, the grants or the harness is refused,
/// or the answer cannot be written. A failing handler is an answer, not an
/// error.
pub fn serve(
    plugin: Plugin,
    harness: Option<&OsStr>,
    hook: Option<&OsStr>,
) -> Result<(), ServeError> {
    let usage = || failed(&"usage: --tack-hook opencode|claude|codex|pi [hook]");
    let harness = harness
        .and_then(OsStr::to_str)
        .and_then(Harness::parse)
        .ok_or_else(usage)?;
    let hook = match hook {
        Some(hook) => Some(hook.to_str().and_then(HookName::parse).ok_or_else(usage)?),
        None => None,
    };
    let (name, version) = (plugin.name(), plugin.version_number());
    let file = GrantsFile::locate(name, |key| std::env::var_os(key))?;
    let Built {
        tools,
        hooks,
        sinks,
        rules,
        isolation,
        ..
    } = plugin.build()?;
    let grants = file.load()?;
    let front = Front::new(isolation.into(), &grants, &tools, &hooks);
    let answered = HookInfo::of(&hooks);
    let state = state_dir(name, |key| std::env::var_os(key));
    let spans = SpanLog::new(state.clone());
    let friction = Friction::new(spans.clone(), rules, version);
    let recorder = Recorder::new(name, Outlet::new(spans, sinks, file), friction);
    let log = Log::new(state);

    let input = read(io::stdin().lock()).map_err(|error| failed(&error))?;
    let answer = respond(harness, hook, &input, &answered, |event| {
        let ungranted = ungranted(&hooks, &grants, event.hook);
        if !ungranted.is_empty() {
            log.skipped(harness, event, &ungranted);
            return Ok(Verdict::allow());
        }
        let outcome = recorder
            .hook(harness, event, || {
                let Ran { result, steps } = run(&front, event, project(harness));
                Ran {
                    result: result.map(|verdict| once(event, verdict)),
                    steps,
                }
            })
            .map_err(|error| error.to_string());
        log.record(harness, event, &outcome);
        outcome
    });
    let mut out = io::stdout().lock();
    out.write_all(answer.as_bytes())
        .and_then(|()| out.flush())
        .map_err(|error| failed(&error))
}

fn failed(reason: &dyn std::fmt::Display) -> ServeError {
    ServeError::Failed {
        code: "hook_failed",
        reason: reason.to_string(),
    }
}

/// The harnesses with no event for `hook`: a plugin answering it installs
/// there without it.
pub fn lacking(hook: HookName) -> Vec<Harness> {
    Harness::ALL
        .into_iter()
        .filter(|&harness| match harness {
            Harness::Claude | Harness::Codex => event_names(hook).is_empty(),
            Harness::Pi => matches!(hook, HookName::Ask | HookName::ToolList | HookName::Models),
            Harness::Opencode => false,
        })
        .collect()
}

/// One line per hook `hooks` answer that some harness lacks, naming them:
/// `pdf-ocr: hook Ask has no event in pi`.
pub fn missing(plugin: &str, hooks: &[tack_plugin::HookHandler]) -> Vec<String> {
    hooks
        .iter()
        .filter_map(|handler| {
            let lacking = lacking(handler.hook());
            (!lacking.is_empty()).then(|| {
                let names: Vec<&str> = lacking.iter().map(|harness| harness.as_str()).collect();
                format!(
                    "{plugin}: hook {} has no event in {}",
                    handler.hook(),
                    names.join(", ")
                )
            })
        })
        .collect()
}

/// What one handler run came to: its verdict, or why it failed.
pub type Outcome = Result<Verdict, String>;

/// The answer to `input` in `harness`'s terms. `run` is called only for an
/// event a hook in `answered` handles; any other event is allowed, and so
/// is an observed hook's, whatever its handler answers.
fn respond(
    harness: Harness,
    hook: Option<HookName>,
    input: &str,
    answered: &[HookInfo],
    run: impl FnOnce(&Event) -> Outcome,
) -> String {
    let event = match (harness, hook) {
        (Harness::Claude | Harness::Codex, Some(hook)) => command::event(hook, input),
        (Harness::Claude | Harness::Codex, None) => None,
        (Harness::Opencode | Harness::Pi, _) => serde_json::from_str::<Event>(input).ok(),
    };
    let event = event.map(|event| with_kinds(harness, event));
    let found = event.as_ref().and_then(|event| {
        answered
            .iter()
            .find(|answered| answered.hook == event.hook && reaches(answered, &event.payload))
            .map(|answered| (event, answered.observe))
    });
    let verdict = match found {
        Some((event, false)) => settle(event, run(event)),
        Some((event, true)) => {
            let _ = run(event);
            Verdict::allow()
        }
        None => Verdict::allow(),
    };

    match harness {
        Harness::Claude | Harness::Codex => {
            hook.map_or_else(String::new, |hook| command::answer(harness, hook, &verdict))
        }
        Harness::Opencode | Harness::Pi => {
            serde_json::to_string(&verdict).unwrap_or_else(|_| r#"{"verdict":"allow"}"#.to_owned())
        }
    }
}

/// A tool hook's event with the kinds of its call, which `.only` reads.
fn with_kinds(harness: Harness, mut event: Event) -> Event {
    if event.hook.is_tool()
        && let Some(fields) = event.payload.as_object_mut()
    {
        let tool = fields
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let input = fields.get("input").unwrap_or(&Value::Null);
        let found = kinds::of(harness, tool, input);
        fields.insert("kinds".to_owned(), serde_json::json!(found));
    }
    event
}

/// Whether a call reaches `answered`: every call does without `.only`.
fn reaches(answered: &HookInfo, payload: &Value) -> bool {
    let Some(only) = &answered.only else {
        return true;
    };
    let tool = payload
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let found: Vec<ToolKind> = payload
        .get("kinds")
        .and_then(|kinds| serde_json::from_value(kinds.clone()).ok())
        .unwrap_or_default();
    only.iter().any(|kind| kind.matches(tool, &found))
}

/// A failing handler denies a tool hook's call and keeps an event hook's
/// event.
fn settle(event: &Event, outcome: Outcome) -> Verdict {
    match outcome {
        Ok(verdict) => verdict,
        Err(reason) if event.hook.is_tool() => {
            Verdict::deny(format!("hook {} failed: {reason}", event.hook))
        }
        Err(_) => Verdict::allow(),
    }
}

/// The folder `harness`'s session works in: the one it runs hooks in. Claude
/// Code runs them where the agent last changed to, and names the session's
/// folder in the environment.
fn project(harness: Harness) -> Option<PathBuf> {
    let named = match harness {
        Harness::Claude => std::env::var_os("CLAUDE_PROJECT_DIR"),
        Harness::Codex | Harness::Opencode | Harness::Pi => None,
    };
    // Resolved, as the working folder its tools run in is.
    named
        .and_then(|folder| PathBuf::from(folder).canonicalize().ok())
        .or_else(|| std::env::current_dir().ok())
}

/// What `hook`'s handler needs that the grants do not give: until the user
/// grants it, the hook does not run and the event goes on.
fn ungranted(hooks: &[tack_plugin::HookHandler], grants: &Grants, hook: HookName) -> Vec<Need> {
    hooks
        .iter()
        .filter(|handler| handler.hook() == hook)
        .flat_map(|handler| handler.required().iter().copied())
        .filter(|need| !grants.allows(&[*need]))
        .collect()
}

/// `verdict`, or an allow for a second nudge since the user's last message.
fn once(event: &Event, verdict: Verdict) -> Verdict {
    let nudged = event.payload.get("nudged") == Some(&Value::Bool(true));
    match verdict {
        Verdict::Annotate { .. } if nudged => Verdict::Allow,
        verdict => verdict,
    }
}

fn run(front: &Front, event: &Event, project: Option<PathBuf>) -> Ran<Verdict> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    match runtime {
        Ok(runtime) => runtime.block_on(front.hook(event.hook, event.payload.clone(), project)),
        Err(error) => {
            let failed = incur::Error::new("hook_failed", format!("hook_failed {error}"));
            Err(failed).into()
        }
    }
}

fn read(input: impl BufRead) -> io::Result<String> {
    let limit = u64::try_from(MAX_MESSAGE).map_or(u64::MAX, |max| max.saturating_add(1));
    let mut text = String::new();
    input.take(limit).read_to_string(&mut text)?;
    if text.len() > MAX_MESSAGE {
        return Err(io::Error::other(format!("event over {MAX_MESSAGE} bytes")));
    }
    Ok(text)
}

#[cfg(test)]
mod tests;
