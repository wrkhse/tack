use std::collections::BTreeSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Need;

/// Maximum folders in each of `read` and `write`.
pub const MAX_FOLDERS: usize = 64;

/// Maximum length of one granted folder's path, in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// The folders and programs a user granted a plugin. Empty grants nothing.
///
/// Every path is absolute, with no `.` or `..` component, within the
/// bounds: a value that breaks a rule cannot be built or decoded. The sandbox
/// gives `read` folders read access, `write` folders read-write access,
/// and lets `exec` programs run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Folders")]
pub struct Grants {
    read: BTreeSet<PathBuf>,
    write: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    exec: BTreeSet<PathBuf>,
}

/// The wire form of `Grants`, checked before it becomes one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Folders {
    #[serde(default)]
    read: BTreeSet<PathBuf>,
    #[serde(default)]
    write: BTreeSet<PathBuf>,
    #[serde(default)]
    exec: BTreeSet<PathBuf>,
}

impl TryFrom<Folders> for Grants {
    type Error = GrantRule;

    fn try_from(folders: Folders) -> Result<Self, GrantRule> {
        Self::new(folders.read, folders.write, folders.exec)
    }
}

impl Grants {
    /// Grants of `read` and `write` folders and `exec` programs.
    ///
    /// # Errors
    ///
    /// The first rule a path or a set breaks.
    pub fn new(
        read: BTreeSet<PathBuf>,
        write: BTreeSet<PathBuf>,
        exec: BTreeSet<PathBuf>,
    ) -> Result<Self, GrantRule> {
        for (cause, folders) in [("read", &read), ("write", &write), ("exec", &exec)] {
            if folders.len() > MAX_FOLDERS {
                return Err(GrantRule::Limit {
                    cause,
                    limit: MAX_FOLDERS,
                });
            }

            for folder in folders {
                Self::check_folder(folder)?;
            }
        }

        Ok(Self { read, write, exec })
    }

    /// Checks one folder's path: absolute, plain names, within the length
    /// bound. Nothing on disk is read.
    ///
    /// # Errors
    ///
    /// `grant_limit`, `grant_relative` or `grant_parent` naming the path.
    pub fn check_folder(path: &Path) -> Result<(), GrantRule> {
        if path.as_os_str().len() > MAX_PATH_BYTES {
            return Err(GrantRule::Limit {
                cause: "path",
                limit: MAX_PATH_BYTES,
            });
        }

        if !path.is_absolute() {
            return Err(GrantRule::folder("grant_relative", path));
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
            return Err(GrantRule::folder("grant_parent", path));
        }

        Ok(())
    }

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

    /// Programs granted to run.
    #[must_use]
    pub const fn exec(&self) -> &BTreeSet<PathBuf> {
        &self.exec
    }

    /// Whether every need has a grant: `FsWrite` a write folder, `FsRead`
    /// any folder, since a write folder is also readable, and `Exec` a
    /// program.
    #[must_use]
    pub fn allows(&self, needs: &[Need]) -> bool {
        needs.iter().all(|need| match need {
            Need::FsRead => !self.read.is_empty() || !self.write.is_empty(),
            Need::FsWrite => !self.write.is_empty(),
            Need::Exec => !self.exec.is_empty(),
        })
    }

    /// The part of these grants a tool with `needs` uses: write folders only
    /// with `FsWrite`, every other granted folder read-only with `FsRead`,
    /// programs only with `Exec`, and nothing for a tool that needs none.
    #[must_use]
    pub fn narrowed(&self, needs: &[Need]) -> Self {
        let write = kept(needs, Need::FsWrite, || self.write.clone());
        let read = kept(needs, Need::FsRead, || {
            self.read
                .union(&self.write)
                .filter(|folder| !write.contains(*folder))
                .cloned()
                .collect()
        });

        Self {
            read,
            write,
            exec: kept(needs, Need::Exec, || self.exec.clone()),
        }
    }
}

/// `folders` when `needs` names `need`; otherwise none, and `folders` is not built.
fn kept(
    needs: &[Need],
    need: Need,
    folders: impl FnOnce() -> BTreeSet<PathBuf>,
) -> BTreeSet<PathBuf> {
    if needs.contains(&need) {
        folders()
    } else {
        BTreeSet::new()
    }
}

/// A rule a grant breaks, with its stable name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantRule {
    /// A bound was exceeded: `cause` names which.
    Limit { cause: &'static str, limit: usize },
    /// A folder is not an absolute, plain path: `cause` is its name.
    Folder { cause: &'static str, path: String },
}

impl GrantRule {
    /// The rule a folder at `path` breaks, named `cause`.
    #[must_use]
    pub fn folder(cause: &'static str, path: &Path) -> Self {
        Self::Folder {
            cause,
            path: path.display().to_string(),
        }
    }

    /// The stable name of the rule.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Limit { .. } => "grant_limit",
            Self::Folder { cause, .. } => cause,
        }
    }
}

impl fmt::Display for GrantRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit { cause, limit } => write!(f, "grant_limit {cause} {limit}"),
            Self::Folder { cause, path } => write!(f, "{cause} {path}"),
        }
    }
}

impl std::error::Error for GrantRule {}

#[cfg(test)]
mod tests {
    use super::*;

    fn grants(read: &[&str], write: &[&str]) -> Grants {
        Grants::new(
            read.iter().map(PathBuf::from).collect(),
            write.iter().map(PathBuf::from).collect(),
            BTreeSet::new(),
        )
        .expect("valid grants")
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
    fn a_tool_gets_only_the_access_its_needs_name() {
        let both = grants(&["/r"], &["/w"]);

        assert_eq!(both.narrowed(&[]), Grants::default());
        assert_eq!(both.narrowed(&[Need::FsRead]), grants(&["/r", "/w"], &[]));
        assert_eq!(both.narrowed(&[Need::FsWrite]), grants(&[], &["/w"]));
        assert_eq!(both.narrowed(&[Need::FsRead, Need::FsWrite]), both);
    }

    #[test]
    fn programs_are_granted_to_exec_only() {
        let program = |path: &str| BTreeSet::from([PathBuf::from(path)]);
        let with = |exec| Grants::new(BTreeSet::new(), BTreeSet::new(), exec);
        let exec =
            Grants::new(program("/r"), BTreeSet::new(), program("/bin/ocr")).expect("program");
        let many: BTreeSet<_> = (0..=MAX_FOLDERS)
            .map(|i| PathBuf::from(format!("/p{i}")))
            .collect();

        assert!(exec.allows(&[Need::Exec, Need::FsRead]));
        assert!(!grants(&["/r"], &[]).allows(&[Need::Exec]));
        assert_eq!(exec.narrowed(&[Need::FsRead]), grants(&["/r"], &[]));
        assert_eq!(exec.narrowed(&[Need::Exec]).exec(), &program("/bin/ocr"));
        assert_eq!(
            with(program("ocr")).map_err(|error| error.code()),
            Err("grant_relative")
        );
        assert_eq!(
            with(many),
            Err(GrantRule::Limit {
                cause: "exec",
                limit: MAX_FOLDERS
            })
        );
        let text = serde_json::to_string(&exec).expect("json");
        assert_eq!(serde_json::from_str::<Grants>(&text).ok(), Some(exec));
    }

    #[test]
    fn a_path_at_the_length_bound_is_checked_further() {
        let at = format!("/{}", "p".repeat(MAX_PATH_BYTES - 1));
        let over = format!("/{}", "p".repeat(MAX_PATH_BYTES));

        assert_eq!(Grants::check_folder(Path::new(&at)), Ok(()));
        assert_eq!(
            Grants::check_folder(Path::new(&over)),
            Err(GrantRule::Limit {
                cause: "path",
                limit: MAX_PATH_BYTES
            })
        );
    }

    #[test]
    fn folders_must_be_absolute_plain_and_within_bounds() {
        let set = |paths: &[&str]| paths.iter().map(PathBuf::from).collect();
        let many: BTreeSet<_> = (0..=MAX_FOLDERS)
            .map(|i| PathBuf::from(format!("/f{i}")))
            .collect();
        let at: BTreeSet<_> = many.iter().skip(1).cloned().collect();

        for (read, cause) in [
            (&["work"][..], "grant_relative"),
            (&["/a/../etc"], "grant_parent"),
            (&["/a/./b"], "grant_parent"),
        ] {
            assert_eq!(
                Grants::new(set(read), BTreeSet::new(), BTreeSet::new()).map_err(|e| e.code()),
                Err(cause)
            );
        }
        assert_eq!(
            Grants::new(BTreeSet::new(), many.clone(), BTreeSet::new()),
            Err(GrantRule::Limit {
                cause: "write",
                limit: MAX_FOLDERS
            })
        );
        assert_eq!(
            Grants::new(many, BTreeSet::new(), BTreeSet::new()),
            Err(GrantRule::Limit {
                cause: "read",
                limit: MAX_FOLDERS
            })
        );
        assert!(Grants::new(at, BTreeSet::new(), BTreeSet::new()).is_ok());
    }

    #[test]
    fn rules_show_their_name_and_detail() {
        assert_eq!(
            GrantRule::Limit {
                cause: "path",
                limit: 9
            }
            .to_string(),
            "grant_limit path 9"
        );
        assert_eq!(
            GrantRule::folder("grant_missing", Path::new("/x")).to_string(),
            "grant_missing /x"
        );
    }
}
