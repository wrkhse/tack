use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use tack_core::Need;

use crate::GrantError;

/// Maximum folders in each of `read` and `write`.
pub const MAX_FOLDERS: usize = 64;

/// Maximum length of one granted folder's path, in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// The folders a user granted a plugin. Empty grants nothing.
///
/// Every folder is absolute, with no `.` or `..` component. The sandbox
/// gives `read` folders read access and `write` folders read-write access.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grants {
    #[serde(default)]
    read: BTreeSet<PathBuf>,
    #[serde(default)]
    write: BTreeSet<PathBuf>,
}

impl Grants {
    /// Folders granted for reading only.
    #[must_use]
    pub const fn read(&self) -> &BTreeSet<PathBuf> {
        &self.read
    }

    /// Folders granted for reading and writing.
    #[must_use]
    pub const fn write(&self) -> &BTreeSet<PathBuf> {
        &self.write
    }

    /// Whether every need has a folder: `FsWrite` a write folder, `FsRead`
    /// any folder, since a write folder is also readable.
    #[must_use]
    pub fn allows(&self, needs: &[Need]) -> bool {
        needs.iter().all(|need| match need {
            Need::FsRead => !self.read.is_empty() || !self.write.is_empty(),
            Need::FsWrite => !self.write.is_empty(),
        })
    }

    /// Adds folders, as given to `grant --read` and `grant --write`: `~`
    /// expands to `home`, and each must resolve to an existing folder.
    /// Symlinks are resolved, so the grant names the real folder.
    ///
    /// # Errors
    ///
    /// `grant_relative`, `grant_parent`, `grant_missing` or
    /// `grant_not_folder` naming the path, and `grant_limit` past the bounds.
    pub fn give(
        &mut self,
        home: &Path,
        read: &[String],
        write: &[String],
    ) -> Result<(), GrantError> {
        for raw in read {
            self.read.insert(resolve(home, raw)?);
        }

        for raw in write {
            self.write.insert(resolve(home, raw)?);
        }

        self.check()
    }

    /// Checks a document read from disk against the folder rules and bounds.
    pub(crate) fn check(&self) -> Result<(), GrantError> {
        for (cause, folders) in [("read", &self.read), ("write", &self.write)] {
            if folders.len() > MAX_FOLDERS {
                return Err(GrantError::Limit {
                    cause,
                    limit: MAX_FOLDERS,
                });
            }

            for folder in folders {
                plain(folder)?;
            }
        }

        Ok(())
    }
}

fn resolve(home: &Path, raw: &str) -> Result<PathBuf, GrantError> {
    let given = match raw.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(raw),
    };

    plain(&given)?;

    let folder = given
        .canonicalize()
        .map_err(|_| folder_error("grant_missing", &given))?;

    if !folder.is_dir() {
        return Err(folder_error("grant_not_folder", &folder));
    }

    plain(&folder)?;
    Ok(folder)
}

/// An absolute path of plain names: no `.`, no `..`, within the length bound.
fn plain(path: &Path) -> Result<(), GrantError> {
    if path.as_os_str().len() > MAX_PATH_BYTES {
        return Err(GrantError::Limit {
            cause: "path",
            limit: MAX_PATH_BYTES,
        });
    }

    if !path.is_absolute() {
        return Err(folder_error("grant_relative", path));
    }

    // Path::components drops interior `.`, so look at the raw text too.
    let dotted = path
        .as_os_str()
        .as_encoded_bytes()
        .split(|byte| *byte == b'/')
        .any(|part| part == b"." || part == b"..");

    if dotted
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(folder_error("grant_parent", path));
    }

    Ok(())
}

fn folder_error(cause: &'static str, path: &Path) -> GrantError {
    GrantError::Folder {
        cause,
        path: path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tack-grants-unit-{name}-{}", std::process::id()));
        fs::create_dir_all(dir.join("work")).expect("scratch");
        dir.canonicalize().expect("canonical")
    }

    fn grants(read: &[&str], write: &[&str]) -> Grants {
        Grants {
            read: read.iter().map(PathBuf::from).collect(),
            write: write.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn each_need_is_met_by_its_folders() {
        let none = Grants::default();
        let read = grants(&["/r"], &[]);
        let write = grants(&[], &["/w"]);

        assert!(none.allows(&[]));
        assert!(!none.allows(&[Need::FsRead]));
        assert!(!none.allows(&[Need::FsWrite]));
        assert!(read.allows(&[Need::FsRead]));
        assert!(!read.allows(&[Need::FsWrite]));
        assert!(!read.allows(&[Need::FsRead, Need::FsWrite]));
        assert!(write.allows(&[Need::FsRead]));
        assert!(write.allows(&[Need::FsWrite, Need::FsRead]));
    }

    #[test]
    fn a_tilde_expands_to_home_only_at_the_start() {
        let home = scratch("tilde");
        let work = home.join("work");
        let mut given = Grants::default();

        given
            .give(
                &home,
                &["~".to_owned()],
                &["~/work".to_owned(), "~//work".to_owned()],
            )
            .expect("tilde folders");

        assert_eq!(given.read().iter().collect::<Vec<_>>(), [&home]);
        assert_eq!(given.write().iter().collect::<Vec<_>>(), [&work]);
        assert_eq!(
            Grants::default()
                .give(&home, &["~work".to_owned()], &[])
                .map_err(|error| error.code()),
            Err("grant_relative")
        );

        fs::remove_dir_all(&home).expect("clean up");
    }

    #[test]
    fn a_path_at_the_length_bound_is_checked_further() {
        let at = format!("/{}", "p".repeat(MAX_PATH_BYTES - 1));
        let over = format!("/{}", "p".repeat(MAX_PATH_BYTES));

        assert_eq!(plain(Path::new(&at)), Ok(()));
        assert_eq!(
            plain(Path::new(&over)),
            Err(GrantError::Limit {
                cause: "path",
                limit: MAX_PATH_BYTES
            })
        );
    }
}
