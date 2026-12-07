use std::fmt;

use incur::Schema;
use incur::schema::Type;
use serde::Deserialize;

/// A file path a tool receives from its caller, as a flag or a JSON string.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Path(std::path::PathBuf);

impl Path {
    /// The path as the standard library's type.
    #[must_use]
    pub fn as_std(&self) -> &std::path::Path {
        &self.0
    }

    /// `name` inside this path.
    #[must_use]
    pub fn join(&self, name: impl AsRef<std::path::Path>) -> Self {
        Self(self.0.join(name))
    }
}

impl From<std::path::PathBuf> for Path {
    fn from(path: std::path::PathBuf) -> Self {
        Self(path)
    }
}

impl Schema for Path {
    fn schema() -> Type {
        String::schema()
    }
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}
