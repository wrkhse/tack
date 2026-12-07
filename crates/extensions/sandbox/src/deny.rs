//! The named deny for a file access the sandbox refused.

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::{Path, PathBuf};

/// A file access the operating system refused: `fs_denied <path>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FsDenied {
    path: PathBuf,
}

impl FsDenied {
    /// The deny for `error`, raised accessing `path`, when the operating
    /// system refused it; `None` for any other failure.
    ///
    /// Seatbelt reports `EPERM` and Landlock `EACCES`; both are
    /// `PermissionDenied`.
    #[must_use]
    pub fn from_io(path: &Path, error: &io::Error) -> Option<Self> {
        (error.kind() == io::ErrorKind::PermissionDenied).then(|| Self {
            path: path.to_path_buf(),
        })
    }

    /// The path that was refused.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Display for FsDenied {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "fs_denied {}", self.path.display())
    }
}

impl Error for FsDenied {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_permission_error_is_named_with_its_path() {
        let path = Path::new("/reference/notes.md");
        let eperm = io::Error::from_raw_os_error(1);
        let eacces = io::Error::from_raw_os_error(13);

        for error in [eperm, eacces] {
            let deny = FsDenied::from_io(path, &error).map(|deny| deny.to_string());

            assert_eq!(deny.as_deref(), Some("fs_denied /reference/notes.md"));
        }
    }

    #[test]
    fn any_other_failure_is_not_a_deny() {
        let missing = io::Error::from(io::ErrorKind::NotFound);

        assert_eq!(FsDenied::from_io(Path::new("/a"), &missing), None);
    }
}
