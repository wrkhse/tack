use tack_core::Deny;
use tokio::io::AsyncReadExt;

use crate::Path;

/// The largest file `Fs::read_to_string` returns, in bytes: a reply must fit in one
/// worker message.
pub const MAX_READ: u64 = 8 * 1024 * 1024;

/// The most entries `Fs::list` returns for one folder.
pub const MAX_ENTRIES: usize = 100_000;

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

/// What a folder entry is. A symbolic link is `Other`: it is never followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A folder.
    Dir,
    /// A regular file.
    File,
    /// Anything else, symbolic links included.
    Other,
}

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The entry's name inside its folder.
    pub name: String,
    /// What the entry is.
    pub kind: Kind,
}

/// File operations whose failures are named denies.
///
/// Each failure is `Deny::FsDenied` when the operating system refuses
/// access, and `Deny::FsFailed` for any other failure.
#[derive(Clone, Copy, Debug)]
pub struct Fs {
    _private: (),
}

impl Fs {
    /// Creates or overwrites the file at `path` with `content`.
    ///
    /// # Errors
    ///
    /// The deny for the failure.
    pub async fn write(self, path: &Path, content: &str) -> Result<(), Deny> {
        tokio::fs::write(path.as_std(), content)
            .await
            .map_err(|error| Deny::fs(path, &error))
    }

    /// The file at `path` as UTF-8 text, at most `MAX_READ` bytes.
    ///
    /// # Errors
    ///
    /// The deny for the failure; `FsFailed` for a larger or non-UTF-8 file.
    pub async fn read_to_string(self, path: &Path) -> Result<String, Deny> {
        let file = tokio::fs::File::open(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        let mut bytes = Vec::new();
        file.take(MAX_READ + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_READ) {
            return Err(failed(path, format!("larger than {MAX_READ} bytes")));
        }

        String::from_utf8(bytes).map_err(|_| failed(path, "not UTF-8 text".to_owned()))
    }

    /// The entries of the folder at `path`, sorted by name, at most
    /// `MAX_ENTRIES`. Names that are not UTF-8 are converted lossily.
    ///
    /// # Errors
    ///
    /// The deny for the failure, also when an entry's type cannot be read;
    /// `FsFailed` past `MAX_ENTRIES`.
    pub async fn list(self, path: &Path) -> Result<Vec<Entry>, Deny> {
        let mut dir = tokio::fs::read_dir(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        let mut entries = Vec::new();
        while let Some(entry) = dir
            .next_entry()
            .await
            .map_err(|error| Deny::fs(path, &error))?
        {
            if entries.len() == MAX_ENTRIES {
                return Err(failed(path, format!("more than {MAX_ENTRIES} entries")));
            }
            let kind = entry
                .file_type()
                .await
                .map_err(|error| Deny::fs(path.join(entry.file_name()), &error))?;
            let kind = if kind.is_dir() {
                Kind::Dir
            } else if kind.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            entries.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind,
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        Ok(entries)
    }

    /// Creates the folder at `path` and any missing parents. An existing
    /// folder succeeds.
    ///
    /// # Errors
    ///
    /// The deny for the failure.
    pub async fn create_dir(self, path: &Path) -> Result<(), Deny> {
        tokio::fs::create_dir_all(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))
    }
}

fn failed(path: &Path, reason: String) -> Deny {
    Deny::FsFailed {
        path: path.to_string(),
        reason,
    }
}
