//! A plugin's folder grants: `grants.toml` in its config folder, written by
//! its `grant` command and read, with hostile-file checks, before it serves.

mod error;
mod file;
mod grants;

pub use error::GrantError;
pub use file::{GrantsFile, MAX_FILE_BYTES};
pub use grants::Asked;
pub use tack_core::{GrantRule, Grants, MAX_FOLDERS, MAX_PATH_BYTES};
