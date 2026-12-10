//! The hook proof plugin: refuses any harness write into a `protected/`
//! folder, in every harness it is installed into.

use tack::sandbox::sandbox;
use tack::{
    Ask, Cx, Deny, Idle, Message, Plugin, Prompt, ToolAfter, ToolBefore, ToolKind, Verdict, hook,
    plugin,
};

/// The folder whose files no agent writes.
pub const PROTECTED: &str = "protected/";

/// The note-check plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("note-check")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Keeps protected/ notes unwritten")
        .hooks([
            hook!(note_check).only([ToolKind::Write, ToolKind::Edit]),
            hook!(note_ran).observe(),
            hook!(note_prompt),
            hook!(note_said),
            hook!(note_idle),
            hook!(note_ask),
        ])
        .register(sandbox())
}

/// Denies a write or edit whose input names a file in `protected/`; no
/// other tool reaches it.
///
/// # Errors
///
/// Never: every call gets a verdict.
pub async fn note_check(call: ToolBefore, _cx: Cx) -> Result<Verdict, Deny> {
    if call.input.to_string().contains(PROTECTED) {
        return Ok(Verdict::deny(format!(
            "note-check: {PROTECTED} is read-only ({})",
            call.tool
        )));
    }

    Ok(Verdict::allow())
}

/// Sees every call once it ran; the harness does not wait for it. Its run
/// is the log's `ToolAfter` line, with the call's kinds.
///
/// # Errors
///
/// Never.
pub async fn note_ran(_call: ToolAfter, _cx: Cx) -> Result<Verdict, Deny> {
    Ok(Verdict::allow())
}

/// The word that keeps a prompt from the agent.
pub const BLOCKED: &str = "#blocked";

/// Keeps a prompt holding `#blocked` from the agent.
///
/// # Errors
///
/// Never.
pub async fn note_prompt(prompt: Prompt, _cx: Cx) -> Result<Verdict, Deny> {
    if prompt.text.contains(BLOCKED) {
        return Ok(Verdict::deny(format!(
            "note-check: {BLOCKED} prompts are kept back"
        )));
    }
    Ok(Verdict::allow())
}

/// Sees every complete message; its run is the log's `Message` line.
///
/// # Errors
///
/// Never.
pub async fn note_said(_message: Message, _cx: Cx) -> Result<Verdict, Deny> {
    Ok(Verdict::allow())
}

/// Sees each finished turn; its run is the log's `Idle` line.
///
/// # Errors
///
/// Never.
pub async fn note_idle(_idle: Idle, _cx: Cx) -> Result<Verdict, Deny> {
    Ok(Verdict::allow())
}

/// Refuses, without asking, any permission question about `protected/`.
///
/// # Errors
///
/// Never.
pub async fn note_ask(ask: Ask, _cx: Cx) -> Result<Verdict, Deny> {
    if ask.input.to_string().contains(PROTECTED) {
        return Ok(Verdict::deny(format!(
            "note-check: {PROTECTED} is read-only ({})",
            ask.tool
        )));
    }
    Ok(Verdict::allow())
}
