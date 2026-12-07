use std::io;

use tack_core::Deny;

use crate::Path;

/// The context a tool runs with: the only way it reaches the outside world.
#[derive(Clone, Debug, Default)]
pub struct Cx {
    _private: (),
}

impl Cx {
    /// A context for one call.
    #[must_use]
    pub const fn new() -> Self {
        Self { _private: () }
    }

    /// File access. Refusals come back as named denies.
    #[must_use]
    pub const fn fs(&self) -> Fs {
        Fs { _private: () }
    }
}

/// File operations whose failures are named denies.
#[derive(Clone, Copy, Debug)]
pub struct Fs {
    _private: (),
}

impl Fs {
    /// Creates or overwrites the file at `path` with `content`.
    ///
    /// # Errors
    ///
    /// `Deny::FsDenied` when the operating system refuses access, and
    /// `Deny::FsFailed` for any other failure.
    pub async fn write(self, path: &Path, content: &str) -> Result<(), Deny> {
        tokio::fs::write(path.as_std(), content)
            .await
            .map_err(|error| deny(path, &error))
    }
}

// The operating system is the authority: no access check runs before the call.
fn deny(path: &Path, error: &io::Error) -> Deny {
    let path = path.to_string();
    match error.kind() {
        io::ErrorKind::PermissionDenied => Deny::FsDenied { path },
        _ => Deny::FsFailed {
            path,
            reason: error.to_string(),
        },
    }
}
