//! Claude Code's and Codex's command hooks: the event as each sends it, and
//! the verdict as each reads it. Their shapes agree except where noted.

use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{HookName, Verdict};

use super::Event;
use crate::install::Harness;

#[derive(Deserialize)]
struct Received {
    hook_event_name: String,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Value,
}

/// The event a command hook's input carries, when tack answers it.
pub fn event(input: &str) -> Option<Event> {
    let input: Received = serde_json::from_str(input).ok()?;

    match input.hook_event_name.as_str() {
        "PreToolUse" => Some(Event {
            hook: HookName::ToolBefore,
            payload: json!({ "tool": input.tool_name?, "input": input.tool_input }),
        }),
        _ => None,
    }
}

/// `verdict` as `harness`'s command hook output. An allow is empty: the
/// harness goes on as it would without the hook.
pub fn answer(harness: Harness, verdict: &Verdict) -> String {
    let output = match verdict {
        Verdict::Allow => return String::new(),
        Verdict::Deny { reason } => json!({
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }),
        Verdict::Rewrite { payload, .. } => {
            let input = payload.get("input").cloned().unwrap_or(Value::Null);
            // Codex takes updatedInput only with an allow. Claude Code takes
            // it alone, so its permission prompt still asks.
            match harness {
                Harness::Codex => json!({ "permissionDecision": "allow", "updatedInput": input }),
                _ => json!({ "updatedInput": input }),
            }
        }
    };
    let mut output = output;
    if let Some(fields) = output.as_object_mut() {
        fields.insert("hookEventName".to_owned(), json!("PreToolUse"));
    }

    json!({ "hookSpecificOutput": output }).to_string()
}
