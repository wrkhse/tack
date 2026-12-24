//! Claude Code's and Codex's command hooks: the event as each sends it, and
//! the verdict as each reads it. Their shapes agree except where noted.

use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{HookName, Verdict};

use super::{Call, Event};
use crate::install::Harness;

#[derive(Deserialize)]
struct Received {
    hook_event_name: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    tool_response: Value,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    last_assistant_message: Option<String>,
    #[serde(default)]
    stop_hook_active: bool,
}

/// The command hook events that raise `hook`: `Message` is the user's
/// prompt and the agent's last message.
pub const fn event_names(hook: HookName) -> &'static [&'static str] {
    match hook {
        HookName::ToolBefore => &["PreToolUse"],
        HookName::ToolAfter => &["PostToolUse"],
        HookName::Prompt => &["UserPromptSubmit"],
        HookName::Message => &["UserPromptSubmit", "Stop"],
        HookName::Idle => &["Stop"],
        HookName::Ask => &["PermissionRequest"],
        HookName::ToolList | HookName::Models => &[],
    }
}

/// `hook`'s event, when the input is a command hook event that raises it.
pub fn event(hook: HookName, input: &str) -> Option<Event> {
    let input: Received = serde_json::from_str(input).ok()?;
    if !event_names(hook).contains(&input.hook_event_name.as_str()) {
        return None;
    }
    let call = input
        .session_id
        .clone()
        .zip(input.tool_use_id.clone())
        .map(|(session, id)| Call { session, id });
    let payload = match hook {
        HookName::ToolBefore | HookName::Ask => {
            json!({ "tool": input.tool_name?, "input": input.tool_input })
        }
        HookName::ToolAfter => json!({
            "tool": input.tool_name?,
            "input": input.tool_input,
            "result": input.tool_response,
        }),
        HookName::Prompt => json!({ "text": input.prompt? }),
        HookName::Message => message(input)?,
        HookName::Idle => json!({ "nudged": input.stop_hook_active }),
        HookName::ToolList | HookName::Models => return None,
    };
    Some(Event {
        hook,
        payload,
        call,
    })
}

fn message(input: Received) -> Option<Value> {
    if input.hook_event_name == "Stop" {
        let text = input
            .last_assistant_message
            .filter(|text| !text.is_empty())?;
        return Some(json!({ "role": "assistant", "text": text }));
    }
    Some(json!({ "role": "user", "text": input.prompt? }))
}

/// `verdict` on `hook` as `harness`'s command hook output. An allow is
/// empty: the harness goes on as it would without the hook. So is a verdict
/// the event cannot take: `Message` is only seen.
pub fn answer(harness: Harness, hook: HookName, verdict: &Verdict) -> String {
    let output = match (hook, verdict) {
        (HookName::ToolBefore, Verdict::Deny { reason }) => specific(
            "PreToolUse",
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
            specific("PreToolUse", fields)
        }
        // The call ran: a block gives the agent the reason, or the rewritten
        // result, in place of the tool's own.
        (HookName::ToolAfter | HookName::Prompt, Verdict::Deny { reason }) => {
            json!({ "decision": "block", "reason": reason })
        }
        (HookName::ToolAfter, Verdict::Rewrite { payload, .. }) => {
            json!({ "decision": "block", "reason": text(payload.get("result")) })
        }
        (HookName::Ask, Verdict::Deny { reason }) => specific(
            "PermissionRequest",
            json!({ "decision": { "behavior": "deny", "message": reason } }),
        ),
        // Codex has no other way to go on; Claude Code shows a block as an error.
        (HookName::Idle, Verdict::Annotate { fields }) => match harness {
            Harness::Codex => json!({ "decision": "block", "reason": text(fields.get("text")) }),
            _ => specific(
                "Stop",
                json!({ "additionalContext": text(fields.get("text")) }),
            ),
        },
        _ => return String::new(),
    };

    output.to_string()
}

fn specific(event: &str, mut fields: Value) -> Value {
    if let Some(object) = fields.as_object_mut() {
        object.insert("hookEventName".to_owned(), json!(event));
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
