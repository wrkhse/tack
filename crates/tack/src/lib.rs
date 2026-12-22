//! Everything a tack plugin imports.

pub use incur::Schema;
pub use tack_core::{
    Ask, Change, CodeMode, Content, Deny, Gate, Hook, HookName, Idle, Limit, Message, ModelEntry,
    Models, Need, Prompt, Role, ToolAfter, ToolBefore, ToolEntry, ToolKind, ToolList, Verdict,
};
pub use tack_plugin::{
    BuildError, Built, CallError, Cx, Entry, Exec, Fs, HookHandler, Isolation, IsolationError,
    Kind, Path, Plugin, Stat, Tool, handler, hook, plugin, tool,
};
pub use tack_plugin_cli::{CHECK_FLAG, HOOK_FLAG, ServeError, cli, serve};
pub use tack_plugin_grants::{GrantError, Grants, GrantsFile};
pub use tack_plugin_telemetry::SpanLog;

/// Where a plugin's spans go: `.telemetry([file("~/traces.jsonl")])`.
pub mod telemetry {
    #[cfg(feature = "otlp")]
    pub use tack_plugin_telemetry::otlp;
    #[cfg(feature = "sqlite")]
    pub use tack_plugin_telemetry::sqlite;
    pub use tack_plugin_telemetry::{Id, Kind, Outcome, Sink, SinkError, Span, file};
}

/// The sandbox each call runs in: `.register(sandbox())`.
#[cfg(feature = "sandbox")]
pub mod sandbox {
    pub use tack_sandbox::{Sandbox, sandbox};
}
