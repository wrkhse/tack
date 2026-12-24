//! A worker's folder grants and the sandbox policy built from them.
//!
//! A policy is data: the folders a worker may read and write, its network
//! and the binary it runs. It becomes a [nono] capability set at the sandbox
//! boundary. nono canonicalizes every granted path, so a missing path is an
//! error rather than a silent gap.
//!
//! On macOS the capability set runs under Seatbelt. With network and DNS
//! blocked, a worker still has `mach-lookup`, `sysctl-read`, read access to
//! `/` itself, `process-fork`, and POSIX shared memory (`ipc-posix-shm-*`).

use std::error::Error;
use std::fmt::{Display, Formatter};
use std::path::{Path, PathBuf};

use nono::{AccessMode, CapabilitySet, NonoError};
use serde::{Deserialize, Serialize};
use tack_core::Grants;

/// What every worker may read and write: programs and shell scripts discard
/// output there. It holds no data.
const DEV_NULL: &str = "/dev/null";

/// The network a worker may reach.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Network {
    /// No network at all.
    #[default]
    Blocked,
}

/// Everything `tack-exec` needs to sandbox a worker.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// The folders the worker may touch.
    pub grants: Grants,
    /// The network the worker may reach.
    pub network: Network,
    /// The worker binary, which runs beside the granted programs.
    pub executable: PathBuf,
}

impl Policy {
    /// Builds the sandbox capabilities the policy describes.
    ///
    /// Every path must be absolute. A write grant is read and write: a folder
    /// a worker may change is one it may read. The executable and each granted
    /// program are granted read, which nono's backends turn into execute.
    /// `/dev/null` is always granted read and write.
    /// The macOS DNS resolver is always blocked.
    ///
    /// On Linux, an ELF64 executable's `PT_INTERP` names a dynamic loader; it
    /// and its Debian-style multiarch library folders are granted read (see
    /// the `loader` module). macOS needs no extra grants: its Seatbelt
    /// profile already allows the system libraries.
    ///
    /// # Errors
    ///
    /// Returns the stage and path when a path is relative or nono refuses it,
    /// and the ELF path when the loader cannot be found or is refused.
    pub fn to_capability_set(&self) -> Result<CapabilitySet, PolicyError> {
        let mut caps = CapabilitySet::new();

        for path in self.grants.read() {
            require_absolute(path)?;
            let path = &seatbelt_alias(path);
            caps = caps.allow_path(path, AccessMode::Read).map_err(|source| {
                PolicyError::ReadPath {
                    path: path.clone(),
                    source,
                }
            })?;
        }

        for path in self.grants.write() {
            require_absolute(path)?;
            let path = &seatbelt_alias(path);
            caps = caps
                .allow_path(path, AccessMode::ReadWrite)
                .map_err(|source| PolicyError::WritePath {
                    path: path.clone(),
                    source,
                })?;
        }

        for path in std::iter::once(&self.executable).chain(self.grants.exec()) {
            caps = allow_program(caps, path)?;
        }

        let caps = caps
            .allow_file(DEV_NULL, AccessMode::ReadWrite)
            .map_err(|source| PolicyError::WritePath {
                path: DEV_NULL.into(),
                source,
            })?;
        let caps = match self.network {
            Network::Blocked => caps.block_network(),
        };

        Ok(caps.block_dns())
    }
}

/// `caps` with `path` granted read, which nono's backends turn into
/// execute, and on Linux its dynamic loader too.
fn allow_program(caps: CapabilitySet, path: &PathBuf) -> Result<CapabilitySet, PolicyError> {
    require_absolute(path)?;
    let caps =
        caps.allow_file(path, AccessMode::Read)
            .map_err(|source| PolicyError::Executable {
                path: path.clone(),
                source,
            })?;

    #[cfg(target_os = "linux")]
    let caps = crate::loader::grant_paths(caps, path)?;

    Ok(caps)
}

/// The path a caller is likely to use for `path`: `/var/x` for
/// `/private/var/x` when `/var` links there, as macOS's `/var`, `/tmp` and
/// `/etc` do. Seatbelt matches the path as the caller wrote it, and nono
/// emits a rule for both the given path and its canonical form; a grant stored
/// canonical would otherwise refuse `$TMPDIR` (`/var/folders/…`). Any other
/// path is itself, and so is every path where the sandbox is not Seatbelt.
fn seatbelt_alias(path: &Path) -> PathBuf {
    alias_for(path, cfg!(target_os = "macos"), |alias| {
        alias.canonicalize().ok()
    })
}

/// `seatbelt_alias` with the platform and the file system as arguments, so
/// every platform's tests cover both branches.
fn alias_for(path: &Path, seatbelt: bool, real: impl Fn(&Path) -> Option<PathBuf>) -> PathBuf {
    if !seatbelt {
        return path.to_path_buf();
    }
    let alias = path
        .strip_prefix("/private")
        .ok()
        .map(|rest| Path::new("/").join(rest))
        .filter(|alias| real(alias).as_deref() == Some(path));

    alias.unwrap_or_else(|| path.to_path_buf())
}

/// A grant has to name absolute paths so the sandbox does not depend on the
/// working directory of the process that builds it.
fn require_absolute(path: &Path) -> Result<(), PolicyError> {
    if path.is_absolute() {
        Ok(())
    } else {
        Err(PolicyError::RelativePath {
            path: path.to_path_buf(),
        })
    }
}

/// The stage of a policy build that failed, and the path it failed on.
#[derive(Debug)]
#[non_exhaustive]
pub enum PolicyError {
    /// A grant named a relative path.
    RelativePath {
        /// The relative path that was rejected.
        path: PathBuf,
    },
    /// A read path was refused by nono.
    ReadPath {
        /// The path nono refused.
        path: PathBuf,
        /// The underlying nono error.
        source: NonoError,
    },
    /// A write path was refused by nono.
    WritePath {
        /// The path nono refused.
        path: PathBuf,
        /// The underlying nono error.
        source: NonoError,
    },
    /// The executable was refused by nono.
    Executable {
        /// The path nono refused.
        path: PathBuf,
        /// The underlying nono error.
        source: NonoError,
    },
    /// A loader named outside the system library roots.
    InterpreterOutsideLibraryRoot {
        /// The interpreter path that was refused.
        path: PathBuf,
    },
    /// A loader in a library layout tack does not support.
    UnsupportedLibraryLayout {
        /// The loader's parent directory.
        dir: PathBuf,
    },
    /// An ELF file that could not be opened or read.
    InterpreterIo {
        /// The ELF file.
        path: PathBuf,
        /// The underlying I/O error.
        source: std::io::Error,
    },
    /// A path that has to be a regular file but is not.
    InterpreterNotAFile {
        /// The path that was refused.
        path: PathBuf,
    },
    /// An ELF file with more program headers than the parser accepts.
    TooManyProgramHeaders {
        /// The ELF file.
        path: PathBuf,
        /// The declared header count.
        count: usize,
    },
    /// An ELF file with a `PT_INTERP` longer than the parser accepts.
    InterpreterTooLong {
        /// The ELF file.
        path: PathBuf,
        /// The declared segment length.
        len: usize,
    },
    /// An ELF file that is structurally invalid.
    MalformedElf {
        /// The ELF file.
        path: PathBuf,
        /// What is wrong with it.
        reason: &'static str,
    },
}

impl Display for PolicyError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RelativePath { path } => {
                write!(f, "grant path is relative: {}", path.display())
            }
            Self::ReadPath { path, source } => {
                write!(f, "granting read on {}: {source}", path.display())
            }
            Self::WritePath { path, source } => {
                write!(f, "granting write on {}: {source}", path.display())
            }
            Self::Executable { path, source } => {
                let path = path.display();
                write!(f, "granting access to the executable at {path}: {source}")
            }
            Self::InterpreterOutsideLibraryRoot { path } => {
                let path = path.display();
                write!(f, "loader outside the system library roots: {path}")
            }
            Self::UnsupportedLibraryLayout { dir } => {
                let dir = dir.display();
                write!(
                    f,
                    "unsupported library layout {dir}: the worker must be statically linked on this host"
                )
            }
            Self::InterpreterIo { path, source } => {
                write!(f, "reading ELF at {}: {source}", path.display())
            }
            Self::InterpreterNotAFile { path } => {
                write!(f, "not a regular file: {}", path.display())
            }
            Self::TooManyProgramHeaders { path, count } => {
                let path = path.display();
                write!(f, "{count} program headers at {path} exceeds the limit")
            }
            Self::InterpreterTooLong { path, len } => {
                let path = path.display();
                write!(f, "PT_INTERP of {len} bytes at {path} exceeds the limit")
            }
            Self::MalformedElf { path, reason } => {
                write!(f, "malformed ELF at {}: {reason}", path.display())
            }
        }
    }
}

impl Error for PolicyError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ReadPath { source, .. }
            | Self::WritePath { source, .. }
            | Self::Executable { source, .. } => Some(source),
            Self::InterpreterIo { source, .. } => Some(source),
            Self::RelativePath { .. }
            | Self::InterpreterOutsideLibraryRoot { .. }
            | Self::UnsupportedLibraryLayout { .. }
            | Self::InterpreterNotAFile { .. }
            | Self::TooManyProgramHeaders { .. }
            | Self::InterpreterTooLong { .. }
            | Self::MalformedElf { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::env;

    use nono::NetworkMode;

    use super::*;

    fn policy(read: Vec<PathBuf>, write: Vec<PathBuf>, network: Network) -> Policy {
        Policy {
            grants: Grants::new(
                read.into_iter().collect(),
                write.into_iter().collect(),
                std::collections::BTreeSet::new(),
            )
            .expect("valid grants"),
            network,
            executable: PathBuf::from("/bin/sh"),
        }
    }

    fn temp() -> PathBuf {
        env::temp_dir().canonicalize().expect("a temp folder")
    }

    #[test]
    fn a_read_grant_reads_and_a_write_grant_also_reads() {
        let (read, write) = (temp(), env::current_dir().expect("a working folder"));
        let caps = policy(vec![read.clone()], vec![write.clone()], Network::Blocked)
            .to_capability_set()
            .ok();
        let covered = caps.map(|caps| {
            [
                caps.path_covered_with_access(&read, AccessMode::Read),
                caps.path_covered_with_access(&read, AccessMode::Write),
                caps.path_covered_with_access(&write, AccessMode::ReadWrite),
            ]
        });

        assert_eq!(covered, Some([true, false, true]));
    }

    #[test]
    fn under_seatbelt_a_private_path_is_named_by_the_root_alias_that_resolves_to_it() {
        let real =
            |alias: &Path| (alias == Path::new("/var/x")).then(|| PathBuf::from("/private/var/x"));
        let alias = |path: &str, seatbelt| alias_for(Path::new(path), seatbelt, real);

        assert_eq!(alias("/private/var/x", true), PathBuf::from("/var/x"));
        assert_eq!(
            alias("/private/var/x", false),
            PathBuf::from("/private/var/x")
        );
        assert_eq!(
            alias("/private/var/y", true),
            PathBuf::from("/private/var/y")
        );
        assert_eq!(alias("/var/x", true), PathBuf::from("/var/x"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_grant_under_private_also_names_its_root_alias_on_macos() {
        let real = temp();
        let alias = seatbelt_alias(&real);
        let caps = policy(Vec::new(), vec![real.clone()], Network::Blocked)
            .to_capability_set()
            .ok();
        let via_alias = Path::new("/").join(real.strip_prefix("/private").unwrap_or(&real));

        assert!(real.starts_with("/private/var"), "{}", real.display());
        assert_eq!(alias, via_alias);
        assert_eq!(
            seatbelt_alias(Path::new("/private/nonexistent/tack")),
            PathBuf::from("/private/nonexistent/tack")
        );
        assert_eq!(
            seatbelt_alias(Path::new("/usr/bin")),
            PathBuf::from("/usr/bin")
        );
        let granted: Option<Vec<_>> = caps.map(|caps| {
            caps.fs_capabilities()
                .iter()
                .map(|cap| (cap.original.clone(), cap.resolved.clone()))
                .collect()
        });
        assert!(
            granted
                .as_ref()
                .is_some_and(|granted| granted.contains(&(alias.clone(), real.clone()))),
            "{granted:?}"
        );
    }

    #[test]
    fn the_network_and_dns_are_blocked() {
        let mode = policy(Vec::new(), Vec::new(), Network::Blocked)
            .to_capability_set()
            .ok()
            .map(|caps| (caps.network_mode().clone(), caps.dns_enabled()));

        assert_eq!(mode, Some((NetworkMode::Blocked, false)));
    }

    #[test]
    fn a_relative_or_missing_path_is_refused_by_name() {
        let missing = PathBuf::from("/nonexistent/tack/work");
        let missing = policy(Vec::new(), vec![missing], Network::Blocked);
        let mut program = policy(Vec::new(), Vec::new(), Network::Blocked);
        program.executable = PathBuf::from("sh");

        assert!(matches!(
            missing.to_capability_set(),
            Err(PolicyError::WritePath { .. })
        ));
        assert!(
            missing
                .to_capability_set()
                .err()
                .is_some_and(|error| error.source().is_some())
        );
        assert!(matches!(
            program.to_capability_set(),
            Err(PolicyError::RelativePath { .. })
        ));
    }

    #[test]
    fn the_wire_form_names_folders_and_network() {
        let json = r#"{"grants":{"read":["/r"],"write":["/w"]},"network":"blocked","executable":"/bin/sh"}"#;
        let decoded: Option<Policy> = serde_json::from_str(json).ok();
        let expected = Policy {
            grants: Grants::new(
                ["/r".into()].into(),
                ["/w".into()].into(),
                std::collections::BTreeSet::new(),
            )
            .expect("valid grants"),
            network: Network::Blocked,
            executable: "/bin/sh".into(),
        };
        let unknown = r#"{"grants":{"run":[]},"network":"blocked","executable":"/bin/sh"}"#;

        assert_eq!(decoded, Some(expected));
        let relative = r#"{"grants":{"read":["r"]},"network":"blocked","executable":"/bin/sh"}"#;

        assert!(serde_json::from_str::<Policy>(unknown).is_err());
        assert!(serde_json::from_str::<Policy>(relative).is_err());
    }
}
