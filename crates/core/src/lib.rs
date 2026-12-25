//! The frame every tack plugin shares: what a tool needs, the folders a user
//! grants, where a tool's code runs, how a call is refused, and what a call
//! returns.

mod grants;
mod hook;
mod isolation;
mod secret;

use std::{fmt, io};

use serde::Serialize;

pub use grants::{GrantRule, Grants, MAX_FOLDERS, MAX_PATH_BYTES};
pub use hook::{
    Ask, Change, CodeMode, Gate, Hook, HookName, Idle, Limit, Message, ModelEntry, Models, Nudge,
    Prompt, Role, ToolAfter, ToolBefore, ToolEntry, ToolKind, ToolList, Verdict,
};
pub use isolation::{Isolation, IsolationError};
pub use secret::{MAX_SECRET_BYTES, SecretName};

/// A capability a tool needs before it may run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    /// Reads files inside granted folders.
    FsRead,
    /// Writes files inside granted folders.
    FsWrite,
    /// Runs granted programs.
    Exec,
}

/// A named refusal: why a call did not do what it was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deny {
    /// The operating system refused access to the path.
    FsDenied {
        /// The path as the caller gave it.
        path: String,
    },
    /// The file operation failed for a reason other than access.
    FsFailed {
        /// The path as the caller gave it.
        path: String,
        /// The operating system's description of the failure.
        reason: String,
    },
    /// The operating system refused to run the program.
    ExecDenied {
        /// The program as the caller gave it.
        program: String,
    },
    /// The program could not run, or failed.
    ExecFailed {
        /// The program as the caller gave it.
        program: String,
        /// Why: the operating system's error, or the program's exit and
        /// error output.
        reason: String,
    },
    /// The arguments are well-formed but cannot be carried out as given.
    Invalid {
        /// Why, for the caller to correct the call.
        reason: String,
    },
    /// The run was asked to stop, or its deadline passed.
    Cancelled,
}

impl Deny {
    /// The deny for `error`, raised accessing `path`: `FsDenied` when the
    /// operating system refused access, `FsFailed` for any other failure.
    ///
    /// Seatbelt reports `EPERM` and Landlock `EACCES`; both are
    /// `PermissionDenied`. No check runs before the access: the operating
    /// system is the authority.
    #[must_use]
    pub fn fs(path: impl fmt::Display, error: &io::Error) -> Self {
        let path = path.to_string();
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::FsDenied { path },
            _ => Self::FsFailed {
                path,
                reason: error.to_string(),
            },
        }
    }

    /// The deny for `error`, raised starting `program`: `ExecDenied` when
    /// the operating system refused it, `ExecFailed` for any other failure.
    #[must_use]
    pub fn exec(program: impl fmt::Display, error: &io::Error) -> Self {
        let program = program.to_string();
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::ExecDenied { program },
            _ => Self::ExecFailed {
                program,
                reason: error.to_string(),
            },
        }
    }

    /// The machine-readable name of the refusal.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::FsDenied { .. } => "fs_denied",
            Self::FsFailed { .. } => "fs_failed",
            Self::ExecDenied { .. } => "exec_denied",
            Self::ExecFailed { .. } => "exec_failed",
            Self::Invalid { .. } => "invalid_args",
            Self::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for Deny {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FsDenied { path } => write!(f, "fs_denied {path}"),
            Self::FsFailed { path, reason } => write!(f, "fs_failed {path}: {reason}"),
            Self::ExecDenied { program } => write!(f, "exec_denied {program}"),
            Self::ExecFailed { program, reason } => write!(f, "exec_failed {program}: {reason}"),
            Self::Invalid { reason } => write!(f, "invalid_args {reason}"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl std::error::Error for Deny {}

/// What a successful call returns to its caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Content {
    text: String,
}

impl Content {
    /// Plain text content.
    #[must_use]
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    /// The text this content carries.
    #[must_use]
    pub fn as_text(&self) -> &str {
        &self.text
    }
}
