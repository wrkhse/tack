//! Declares a tack plugin: its tools, what each needs, where their code runs,
//! and the context a tool runs with.

mod cx;
mod isolation;
mod path;
mod plugin;
mod tool;

pub use cx::{Cx, Entry, Fs, Kind, MAX_ENTRIES, MAX_READ};
pub use isolation::{Isolation, IsolationError};
pub use path::Path;
pub use plugin::{BuildError, Built, Plugin, plugin};
pub use tool::{CallError, Forward, Pending, Tool};
