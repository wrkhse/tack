use std::collections::BTreeSet;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{MAX_SECRET_BYTES, Need, SecretName};

/// Maximum folders in each of `read` and `write`.
pub const MAX_FOLDERS: usize = 64;

/// Maximum length of one granted host's name, in bytes: DNS's own.
pub const MAX_HOST_BYTES: usize = 253;

/// Maximum length of one granted folder's path, in bytes.
pub const MAX_PATH_BYTES: usize = 4096;

/// The folders, programs, hosts and secrets a user granted a plugin. Empty grants nothing.
///
/// Every path is absolute, with no `.` or `..` component, within the
/// bounds: a value that breaks a rule cannot be built or decoded. The sandbox
/// gives `read` folders read access, `write` folders read-write access,
/// and lets `exec` programs run. A host is a lowercase name or IPv4 address.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Folders")]
pub struct Grants {
    read: BTreeSet<PathBuf>,
    write: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    exec: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    hosts: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    secrets: BTreeSet<SecretName>,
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
    #[serde(default)]
    hosts: BTreeSet<String>,
    #[serde(default)]
    secrets: BTreeSet<SecretName>,
}

impl TryFrom<Folders> for Grants {
    type Error = GrantRule;

    fn try_from(folders: Folders) -> Result<Self, GrantRule> {
        Self::new(folders.read, folders.write, folders.exec)?
            .with_hosts(folders.hosts)?
            .with_secrets(folders.secrets)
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

        Ok(Self {
            read,
            write,
            exec,
            hosts: BTreeSet::new(),
            secrets: BTreeSet::new(),
        })
    }

    /// These grants with `hosts` in place of their own.
    ///
    /// # Errors
    ///
    /// `grant_host` naming the first that is no host name, and `grant_limit`
    /// past the bounds.
    pub fn with_hosts(self, hosts: BTreeSet<String>) -> Result<Self, GrantRule> {
        if hosts.len() > MAX_FOLDERS {
            return Err(GrantRule::Limit {
                cause: "hosts",
                limit: MAX_FOLDERS,
            });
        }
        for host in &hosts {
            Self::check_host(host)?;
        }

        Ok(Self { hosts, ..self })
    }

    /// These grants with `secrets` in place of their own.
    ///
    /// # Errors
    ///
    /// `grant_limit` past the bound.
    pub fn with_secrets(self, secrets: BTreeSet<SecretName>) -> Result<Self, GrantRule> {
        if secrets.len() > MAX_FOLDERS {
            return Err(GrantRule::Limit {
                cause: "secrets",
                limit: MAX_FOLDERS,
            });
        }

        Ok(Self { secrets, ..self })
    }

    /// Checks one host: a lowercase name or IPv4 address alone, with no
    /// scheme, port or path.
    ///
    /// # Errors
    ///
    /// `grant_host` naming it.
    pub fn check_host(host: &str) -> Result<(), GrantRule> {
        let label = |label: &str| {
            !label.is_empty()
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        };
        if host.len() <= MAX_HOST_BYTES && host.split('.').all(label) {
            Ok(())
        } else {
            Err(GrantRule::Host {
                host: host.to_owned(),
            })
        }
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

    /// Hosts granted to reach.
    #[must_use]
    pub const fn hosts(&self) -> &BTreeSet<String> {
        &self.hosts
    }

    /// Secrets granted to use, by name.
    #[must_use]
    pub const fn secrets(&self) -> &BTreeSet<SecretName> {
        &self.secrets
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
    /// programs only with `Exec`, and nothing for a tool that needs none. No
    /// tool can need a host or a secret yet, so none gets one.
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
            hosts: BTreeSet::new(),
            secrets: BTreeSet::new(),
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
    /// Not a host name.
    Host { host: String },
    /// Not a secret's name, which is not repeated: it may be the value.
    Secret,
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
            Self::Host { .. } => "grant_host",
            Self::Secret => "grant_secret",
        }
    }
}

impl fmt::Display for GrantRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Limit { cause, limit } => write!(f, "grant_limit {cause} {limit}"),
            Self::Folder { cause, path } => write!(f, "{cause} {path}"),
            Self::Host { host } => write!(f, "grant_host {host}"),
            Self::Secret => write!(
                f,
                "grant_secret a name is at most {MAX_SECRET_BYTES} lowercase letters, digits, - and _, starting with a letter"
            ),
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
    fn a_host_is_a_plain_name_and_reaches_no_tool() {
        let with = |hosts: &[&str]| {
            Grants::default().with_hosts(hosts.iter().map(|host| (*host).to_owned()).collect())
        };
        let granted = with(&["api.github.com", "127.0.0.1", "localhost"]).expect("hosts");
        let long = "a".repeat(MAX_HOST_BYTES + 1);

        for host in [
            "",
            "API.github.com",
            "https://a.b",
            "a.b:443",
            "a.b/c",
            "*.a.b",
            "a..b",
            &long,
        ] {
            assert_eq!(with(&[host]).map_err(|e| e.code()), Err("grant_host"));
        }
        assert_eq!(granted.narrowed(&[Need::Exec]).hosts(), &BTreeSet::new());
        let text = serde_json::to_string(&granted).expect("json");
        assert_eq!(serde_json::from_str::<Grants>(&text).ok(), Some(granted));
        assert!(serde_json::from_str::<Grants>(r#"{"hosts":["a b"]}"#).is_err());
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
