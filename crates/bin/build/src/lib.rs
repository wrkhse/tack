//! Public API for the tack build pipeline: a Rust plugin package becomes
//! one binary with `tack-exec` beside it.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

mod mcp;

pub use mcp::{CARGO_DEADLINE, CHECK_DEADLINE, MAX_CARGO_OUTPUT, MAX_CHECK_OUTPUT, build_mcp};

#[derive(Debug)]
pub enum BuildError {
    Io(std::io::Error),
    NotRustPlugin(PathBuf),
    Cargo(String),
    PluginBinaries(usize),
    TackExecMissing(tack_sandbox::ExecMissing),
    Definition(String),
    Copy {
        from: PathBuf,
        to: PathBuf,
        source: std::io::Error,
    },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "io:{error}"),
            Self::NotRustPlugin(dir) => {
                write!(f, "not_a_rust_plugin:{} has no Cargo.toml", dir.display())
            }
            Self::Cargo(reason) => write!(f, "cargo:{reason}"),
            Self::PluginBinaries(count) => {
                write!(
                    f,
                    "plugin_binaries:the package has {count} binaries, not one"
                )
            }
            Self::TackExecMissing(missing) => write!(f, "tack_exec_missing:{missing}"),
            Self::Definition(reason) => write!(f, "definition:{reason}"),
            Self::Copy { from, to, source } => {
                let (from, to) = (from.display(), to.display());
                write!(f, "copy:{from} to {to}: {source}")
            }
        }
    }
}

impl Error for BuildError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::NotRustPlugin(_)
            | Self::Cargo(_)
            | Self::PluginBinaries(_)
            | Self::Definition(_) => None,
            Self::TackExecMissing(error) => Some(error),
            Self::Copy { source, .. } => Some(source),
            Self::Io(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_error_reports_the_underlying_source() {
        let io = BuildError::Io(std::io::Error::other("disk"));
        let copy = BuildError::Copy {
            from: PathBuf::from("/a"),
            to: PathBuf::from("/b"),
            source: std::io::Error::other("full"),
        };

        assert_eq!(io.to_string(), "io:disk");
        assert_eq!(copy.to_string(), "copy:/a to /b: full");
        assert!(io.source().is_some() && copy.source().is_some());
        assert!(BuildError::Cargo("x".to_owned()).source().is_none());
    }
}
