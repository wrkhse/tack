//! Declares a tack plugin: its tools, what each needs, where their code runs,
//! and the context a tool runs with.

mod cx;
mod extension;
mod hook;
mod limit;
mod path;
mod plugin;
mod task;
mod time;
mod tool;

pub use cx::{Call, Cx, Entry, Exec, Fs, Kind, MAX_ENTRIES, MAX_READ, Stat};
pub use extension::{Commands, Extension, ExtensionCommand, Host};
pub use hook::HookHandler;
pub use limit::{DEFAULT_LIMIT, MAX_LIMIT_SECS};
pub use path::Path;
pub use plugin::{BuildError, Built, Plugin, plugin};
pub use tack_core::{
    Ask, Change, CodeMode, Gate, Hook, HookName, Idle, Isolation, IsolationError, Limit, Message,
    ModelEntry, Models, Nudge, Prompt, Role, ToolAfter, ToolBefore, ToolEntry, ToolKind, ToolList,
    Verdict,
};
pub use tack_plugin_macros::handler;
pub use task::{Failure, Task};
pub use time::{Stop, TestClock};
pub use tool::{CallError, Forward, Meta, Pending, Refused, Tool};
