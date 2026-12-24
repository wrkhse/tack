//! Everything a tack plugin imports.

pub use incur::Schema;
pub use tack_core::{
    Ask, Change, CodeMode, Content, Deny, Gate, Hook, HookName, Idle, Limit, Message, ModelEntry,
    Models, Need, Nudge, Prompt, Role, SecretName, ToolAfter, ToolBefore, ToolEntry, ToolKind,
    ToolList, Verdict, secret,
};
pub use tack_plugin::{
    BuildError, Built, Call, CallError, Cx, Entry, Exec, Fs, HookHandler, Isolation,
    IsolationError, Kind, Path, Plugin, Stat, Tool, handler, hook, plugin, tool,
};
pub use tack_plugin_cli::{CHECK_FLAG, HOOK_FLAG, ServeError, cli, serve};
pub use tack_plugin_grants::{GrantError, Grants, GrantsFile};
pub use tack_plugin_telemetry::SpanLog;

/// When a finished run is friction:
/// `.friction([Rule::repeated_calls(5).except("wait")])`.
pub mod friction {
    pub use tack_plugin_friction::Rule;
}

/// Where a plugin's spans go: `.telemetry([file("~/traces.jsonl")])`.
pub mod telemetry {
    #[cfg(feature = "d1")]
    pub use tack_plugin_telemetry::d1;
    #[cfg(feature = "sqlite")]
    pub use tack_plugin_telemetry::sqlite;
    pub use tack_plugin_telemetry::{Id, Kind, OpenStep, Outcome, Sink, SinkError, Span, file};
    #[cfg(feature = "otlp")]
    pub use tack_plugin_telemetry::{axiom, otlp, otlp_with};
}

/// The sandbox each call runs in: `.register(sandbox())`.
#[cfg(feature = "sandbox")]
pub mod sandbox {
    pub use tack_sandbox::{Sandbox, sandbox};
}
