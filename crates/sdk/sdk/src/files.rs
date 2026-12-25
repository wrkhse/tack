use tack_core::{Deny, Need};
use tokio::io::AsyncReadExt;

use crate::{Capability, Path};

/// The largest file `read_to_string` returns, in bytes: a reply must fit in one
/// worker message.
pub const MAX_READ: u64 = 8 * 1024 * 1024;

/// The most entries `list` returns for one folder.
pub const MAX_ENTRIES: usize = 100_000;

/// Reading files and folders in every folder the user granted.
///
/// Each failure is `Deny::FsDenied` when the operating system refuses
/// access, and `Deny::FsFailed` for any other failure. Writing takes
/// `WriteFiles`:
///
/// ```compile_fail,E0599
/// # use tack_plugin::{Path, ReadFiles};
/// # use tack_core::Deny;
/// async fn save(files: ReadFiles, path: &Path) -> Result<(), Deny> {
///     files.write(path, "new").await
/// }
/// ```
#[derive(Clone, Copy, Debug)]
pub struct ReadFiles {
    _private: (),
}

/// Writing files in the folders the user granted for writing, and reading
/// them back. A folder granted only for reading takes `ReadFiles`.
///
/// Failures are named as `ReadFiles` names them.
#[derive(Clone, Copy, Debug)]
pub struct WriteFiles {
    _private: (),
}

impl Capability for ReadFiles {
    const NEED: Need = Need::FsRead;

    fn given() -> Self {
        Self { _private: () }
    }
}

impl Capability for WriteFiles {
    const NEED: Need = Need::FsWrite;

    fn given() -> Self {
        Self { _private: () }
    }
}

macro_rules! reads {
    ($files:ty) => {
        impl $files {
            /// The file at `path` as UTF-8 text, at most `MAX_READ` bytes.
            ///
            /// # Errors
            ///
            /// The deny for the failure; `FsFailed` for a larger or non-UTF-8 file.
            pub async fn read_to_string(self, path: &Path) -> Result<String, Deny> {
                read_to_string(path).await
            }

            /// The size, change time and type of the file at `path`, following
            /// symbolic links.
            ///
            /// # Errors
            ///
            /// The deny for the failure.
            pub async fn stat(self, path: &Path) -> Result<Stat, Deny> {
                stat(path).await
            }

            /// The entries of the folder at `path`, sorted by name, at most
            /// `MAX_ENTRIES`. Names that are not UTF-8 are converted lossily.
            ///
            /// # Errors
            ///
            /// The deny for the failure, also when an entry's type cannot be read;
            /// `FsFailed` past `MAX_ENTRIES`.
            pub async fn list(self, path: &Path) -> Result<Vec<Entry>, Deny> {
                list(path).await
            }
        }
    };
}
reads!(ReadFiles);
reads!(WriteFiles);

impl WriteFiles {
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

/// A file's size and when it last changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// Its size, in bytes.
    pub size: u64,
    /// When it last changed, in milliseconds since the Unix epoch.
    pub modified_ms: u128,
    /// Whether it is a regular file.
    pub is_file: bool,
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

async fn read_to_string(path: &Path) -> Result<String, Deny> {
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

async fn stat(path: &Path) -> Result<Stat, Deny> {
    let meta = tokio::fs::metadata(path.as_std())
        .await
        .map_err(|error| Deny::fs(path, &error))?;
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis());
    Ok(Stat {
        size: meta.len(),
        modified_ms,
        is_file: meta.is_file(),
    })
}

async fn list(path: &Path) -> Result<Vec<Entry>, Deny> {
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

fn failed(path: &Path, reason: String) -> Deny {
    Deny::FsFailed {
        path: path.to_string(),
        reason,
    }
}
