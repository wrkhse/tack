//! The hook proof plugin: refuses any harness write into a `protected/`
//! folder, in every harness it is installed into.

use tack::sandbox::sandbox;
use tack::{Cx, Deny, Plugin, ToolAfter, ToolBefore, Verdict, hook, plugin};

/// The folder whose files no agent writes.
pub const PROTECTED: &str = "protected/";

/// The note-check plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("note-check")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Keeps protected/ notes unwritten")
        .hooks([hook!(note_check), hook!(note_ran).observe()])
        .register(sandbox())
}

/// Denies a call whose input names a file in `protected/`.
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

/// Sees each call once it ran; the harness does not wait for it. Its run is
/// the log's `ToolAfter` line.
///
/// # Errors
///
/// Never.
pub async fn note_ran(_call: ToolAfter, _cx: Cx) -> Result<Verdict, Deny> {
    Ok(Verdict::allow())
}
