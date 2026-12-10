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
    #[serde(default)]
    tool_response: Value,
}

/// The command hook event that raises `hook`.
pub const fn event_name(hook: HookName) -> &'static str {
    match hook {
        HookName::ToolBefore => "PreToolUse",
        HookName::ToolAfter => "PostToolUse",
    }
}

/// `hook`'s event, when the input is the command hook event that raises it.
pub fn event(hook: HookName, input: &str) -> Option<Event> {
    let input: Received = serde_json::from_str(input).ok()?;
    if input.hook_event_name != event_name(hook) {
        return None;
    }
    let tool = input.tool_name?;

    let payload = match hook {
        HookName::ToolBefore => json!({ "tool": tool, "input": input.tool_input }),
        HookName::ToolAfter => json!({
            "tool": tool,
            "input": input.tool_input,
            "result": input.tool_response,
        }),
    };
    Some(Event { hook, payload })
}

/// `verdict` on `hook` as `harness`'s command hook output. An allow is
/// empty: the harness goes on as it would without the hook.
pub fn answer(harness: Harness, hook: HookName, verdict: &Verdict) -> String {
    let output = match (hook, verdict) {
        (_, Verdict::Allow) => return String::new(),
        (HookName::ToolBefore, Verdict::Deny { reason }) => specific(
            hook,
            json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }),
        ),
        (HookName::ToolBefore, Verdict::Rewrite { payload, .. }) => {
            let input = payload.get("input").cloned().unwrap_or(Value::Null);
            // Codex takes updatedInput only with an allow. Claude Code takes
            // it alone, so its permission prompt still asks.
            let fields = match harness {
                Harness::Codex => json!({ "permissionDecision": "allow", "updatedInput": input }),
                _ => json!({ "updatedInput": input }),
            };
            specific(hook, fields)
        }
        // The call ran: a block gives the agent the reason, or the rewritten
        // result, in place of the tool's own.
        (HookName::ToolAfter, Verdict::Deny { reason }) => {
            json!({ "decision": "block", "reason": reason })
        }
        (HookName::ToolAfter, Verdict::Rewrite { payload, .. }) => {
            json!({ "decision": "block", "reason": text(payload.get("result")) })
        }
    };

    output.to_string()
}

fn specific(hook: HookName, mut fields: Value) -> Value {
    if let Some(object) = fields.as_object_mut() {
        object.insert("hookEventName".to_owned(), json!(event_name(hook)));
    }
    json!({ "hookSpecificOutput": fields })
}

/// A result as the agent reads it: a string as is, anything else as JSON.
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(value) => value.to_string(),
        None => String::new(),
    }
}
