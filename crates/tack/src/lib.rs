//! Everything a tack plugin imports.

pub use incur::Schema;
pub use tack_core::{
    Ask, Change, CodeMode, Content, Deny, Gate, Hook, HookName, Idle, Limit, Message, ModelEntry,
    Models, Need, Nudge, Prompt, Role, SecretName, ToolAfter, ToolBefore, ToolEntry, ToolKind,
    ToolList, Verdict, secret,
};
pub use tack_plugin::{
    BuildError, Built, Call, CallError, Capability, Commands, Cx, Entry, Exec, Extension, Failure,
    HookHandler, Host, Isolation, IsolationError, Kind, Path, Plugin, ReadFiles, Stat, Stop, Task,
    Tool, WriteFiles, handler, hook, plugin, tool,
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

/// A plugin's long-running tasks: `.register(daemon().task(run))`.
#[cfg(feature = "daemon")]
pub mod daemon {
    pub use tack_plugin_daemon::{Daemon, daemon};
}

/// What a plugin's tests run its handlers and tasks with.
pub mod testing {
    pub use tack_plugin::TestClock;
}

/// The sandbox each call runs in: `.register(sandbox())`.
#[cfg(feature = "sandbox")]
pub mod sandbox {
    pub use tack_sandbox::{Sandbox, sandbox};
}
