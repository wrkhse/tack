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
mod log;

use std::ffi::OsStr;
use std::io::{self, BufRead, Read, Write};

use serde::Deserialize;
use serde_json::Value;
use tack_core::{HookName, Verdict};
use tack_plugin::{Built, Plugin};
use tack_plugin_grants::GrantsFile;

use crate::ServeError;
use crate::install::Harness;
use crate::worker::{Front, MAX_MESSAGE};

pub use log::{Log, MAX_LOG};

/// The argument that starts the plugin binary as a hook: `--tack-hook claude`.
pub const HOOK_FLAG: &str = "--tack-hook";

/// One event, as tack's hooks see it.
#[derive(Debug, PartialEq, Eq, Deserialize)]
pub struct Event {
    pub hook: HookName,
    pub payload: Value,
}

/// Runs the hook the event on standard input names, for `harness`.
///
/// # Errors
///
/// `ServeError` when the definition, the grants or the harness is refused,
/// or the answer cannot be written. A failing handler is an answer, not an
/// error.
pub fn serve(plugin: Plugin, harness: Option<&OsStr>) -> Result<(), ServeError> {
    let harness = harness
        .and_then(OsStr::to_str)
        .and_then(Harness::parse)
        .ok_or_else(|| failed(&"usage: --tack-hook opencode|claude|codex|pi"))?;
    let name = plugin.name();
    let file = GrantsFile::locate(name, |key| std::env::var_os(key))?;
    let Built {
        tools,
        hooks,
        isolation,
    } = plugin.build()?;
    let grants = file.load()?;
    let front = Front::new(isolation, &grants, &tools);
    let answered: Vec<HookName> = hooks.iter().map(tack_plugin::HookHandler::hook).collect();
    let log = Log::locate(name, |key| std::env::var_os(key));

    let input = read(io::stdin().lock()).map_err(|error| failed(&error))?;
    let answer = respond(harness, &input, &answered, |event| {
        let outcome = run(&front, event);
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

/// What one handler run came to: its verdict, or why it failed.
pub type Outcome = Result<Verdict, String>;

/// The answer to `input` in `harness`'s terms. `run` is called only for an
/// event a hook in `answered` handles; any other event is allowed.
fn respond(
    harness: Harness,
    input: &str,
    answered: &[HookName],
    run: impl FnOnce(&Event) -> Outcome,
) -> String {
    let event = match harness {
        Harness::Claude | Harness::Codex => command::event(input),
        Harness::Opencode | Harness::Pi => serde_json::from_str(input).ok(),
    };
    let verdict = match event {
        Some(event) if answered.contains(&event.hook) => settle(&event, run(&event)),
        _ => Verdict::allow(),
    };

    match harness {
        Harness::Claude | Harness::Codex => command::answer(harness, &verdict),
        Harness::Opencode | Harness::Pi => {
            serde_json::to_string(&verdict).unwrap_or_else(|_| r#"{"verdict":"allow"}"#.to_owned())
        }
    }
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

fn run(front: &Front, event: &Event) -> Outcome {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;

    runtime
        .block_on(front.hook(event.hook, event.payload.clone()))
        .map_err(|error| error.to_string())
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
