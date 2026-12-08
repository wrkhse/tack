//! Everything a tack plugin imports.

pub use incur::Schema;
pub use tack_core::{Content, Deny, Need};
pub use tack_plugin::{
    BuildError, Built, CallError, Cx, Entry, Fs, Isolation, IsolationError, Kind, Path, Plugin,
    Tool, handler, plugin, tool,
};
pub use tack_plugin_cli::{CHECK_FLAG, ServeError, cli, serve};
pub use tack_plugin_grants::{GrantError, Grants, GrantsFile};

/// The sandbox each call runs in: `.register(sandbox())`.
#[cfg(feature = "sandbox")]
pub mod sandbox {
    pub use tack_sandbox::{Sandbox, sandbox};
}
