use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;
use rustix::io::Errno;
use rustix::process::geteuid;
use serde::Deserialize;

use tack_core::{GrantRule, Grants};

use crate::GrantError;

/// Maximum bytes read from `grants.toml`, sized for the folder bounds.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

// The one safe open: O_NOFOLLOW (no final symlink), O_NONBLOCK (no blocking
// on a FIFO) and O_CLOEXEC (no descriptor inherited by child processes), as
// rustix defines them for the target, since their values differ by
// architecture.
const fn safe_open_flags() -> i32 {
    let flags = OFlags::NOFOLLOW
        .union(OFlags::NONBLOCK)
        .union(OFlags::CLOEXEC);

    i32::from_ne_bytes(flags.bits().to_ne_bytes())
}

/// Where a plugin's grants live: `$XDG_CONFIG_HOME/<plugin>/grants.toml`,
/// or `~/.config/<plugin>/grants.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantsFile {
    home: PathBuf,
    config: PathBuf,
    folder: PathBuf,
}

impl GrantsFile {
    /// Finds the plugin's grants file from `HOME` and `XDG_CONFIG_HOME`, as
    /// `env` reads them. A relative `XDG_CONFIG_HOME` is ignored, as the XDG
    /// spec requires.
    ///
    /// # Errors
    ///
    /// `grant_no_home` without an absolute `HOME`, and `grant_plugin_name`
    /// when the name is not one plain folder name.
    pub fn locate(
        plugin: &str,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Self, GrantError> {
        let plain_name = !plugin.is_empty()
            && plugin
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));

        if !plain_name {
            return Err(GrantError::PluginName {
                name: plugin.to_owned(),
            });
        }

        let home = env("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or(GrantError::NoHome)?;
        let config = env("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|config| config.is_absolute())
            .unwrap_or_else(|| home.join(".config"));

        Ok(Self {
            folder: config.join(plugin),
            config,
            home,
        })
    }

    /// The plugin's config folder, which holds `grants.toml`.
    #[must_use]
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The user's config folder: `$XDG_CONFIG_HOME` when absolute, else
    /// `~/.config`.
    #[must_use]
    pub fn config(&self) -> &Path {
        &self.config
    }

    /// The user's home folder.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The path of `grants.toml`.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.folder.join("grants.toml")
    }

    /// Reads the grants. A missing file or folder grants nothing.
    ///
    /// # Errors
    ///
    /// `grant_symlink` for a symlink or anything but a regular file,
    /// `grant_owner` when the file or its folder is another user's or
    /// writable by group or other, `grant_limit` past the bounds, and
    /// `grant_parse` or a folder cause for a malformed document.
    pub fn load(&self) -> Result<Grants, GrantError> {
        match fs::metadata(&self.folder) {
            Ok(meta) => owned(&meta)?,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Grants::default()),
            Err(error) => return Err(GrantError::io(&self.folder, &error)),
        }

        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(safe_open_flags())
            .open(self.path())
        {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Grants::default()),
            Err(error) => return Err(open_error(&self.path(), &error)),
        };

        let meta = file
            .metadata()
            .map_err(|error| GrantError::io(&self.path(), &error))?;

        if !meta.file_type().is_file() {
            return Err(GrantError::Symlink);
        }

        owned(&meta)?;
        parse(&read_bounded(file, &self.path())?)
    }

    /// Adds folders, programs and hosts to the grants and saves them, as
    /// `grant --read --write --exec --host`.
    ///
    /// # Errors
    ///
    /// Any error of `load` or of resolving a folder, and `grant_io` when the file
    /// cannot be written.
    pub fn give(
        &self,
        read: &[String],
        write: &[String],
        exec: &[String],
        hosts: &[String],
    ) -> Result<Grants, GrantError> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)
            .map_err(|error| GrantError::io(&self.folder, &error))?;

        let grants = crate::grants::give(&self.load()?, &self.home, read, write, exec, hosts)?;
        self.save(&grants)?;

        Ok(grants)
    }

    /// Takes folders, programs and hosts away from the grants and saves them,
    /// as `grant --read --write --exec --host --remove`.
    ///
    /// # Errors
    ///
    /// Any error of `load`, a folder rule the arguments break, and
    /// `grant_io` when the file cannot be written.
    pub fn take(
        &self,
        read: &[String],
        write: &[String],
        exec: &[String],
        hosts: &[String],
    ) -> Result<Grants, GrantError> {
        let grants = crate::grants::take(&self.load()?, &self.home, read, write, exec, hosts)?;
        if self.path().exists() {
            self.save(&grants)?;
        }

        Ok(grants)
    }

    // Writes beside the file, then renames over it, so a reader sees the old
    // grants or the new ones and never a part.
    fn save(&self, grants: &Grants) -> Result<(), GrantError> {
        let text = toml::to_string(grants).map_err(|error| GrantError::Parse {
            reason: error.to_string(),
        })?;
        let staged = self.folder.join(".grants.toml.new");

        // A file left by an interrupted grant goes; when it cannot, the
        // create_new below refuses to reuse it.
        let _ = fs::remove_file(&staged);

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)
            .map_err(|error| GrantError::io(&staged, &error))?;

        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| fs::rename(&staged, self.path()))
            .map_err(|error| GrantError::io(&self.path(), &error))
    }
}

fn owned(meta: &fs::Metadata) -> Result<(), GrantError> {
    if meta.uid() != geteuid().as_raw() || meta.mode() & 0o022 != 0 {
        return Err(GrantError::Owner);
    }

    Ok(())
}

fn read_bounded(file: fs::File, path: &Path) -> Result<String, GrantError> {
    let limit = GrantError::Rule(GrantRule::Limit {
        cause: "file_bytes",
        limit: MAX_FILE_BYTES,
    });
    let cap = u64::try_from(MAX_FILE_BYTES.saturating_add(1)).map_err(|_| limit.clone())?;
    let mut bytes = Vec::new();

    file.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|error| GrantError::io(path, &error))?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err(limit);
    }

    String::from_utf8(bytes).map_err(|_| GrantError::Parse {
        reason: "not UTF-8".to_owned(),
    })
}

/// `grants.toml` as written, before its folders are checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default)]
    read: BTreeSet<PathBuf>,
    #[serde(default)]
    write: BTreeSet<PathBuf>,
    #[serde(default)]
    exec: BTreeSet<PathBuf>,
    #[serde(default)]
    hosts: BTreeSet<String>,
}

fn parse(text: &str) -> Result<Grants, GrantError> {
    let document: Document = toml::from_str(text).map_err(|error| GrantError::Parse {
        reason: error.message().to_owned(),
    })?;

    Ok(Grants::new(document.read, document.write, document.exec)?.with_hosts(document.hosts)?)
}

fn open_error(path: &Path, error: &io::Error) -> GrantError {
    if error.raw_os_error() == Some(Errno::LOOP.raw_os_error()) {
        return GrantError::Symlink;
    }

    GrantError::io(path, error)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;

    #[test]
    fn the_safe_open_flags_are_the_targets_own() {
        assert_eq!(
            safe_open_flags(),
            libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC
        );
    }

    #[test]
    fn a_document_parses_and_unknown_keys_are_refused() {
        let grants = parse("read = [\"/a\"]\nwrite = [\"/b\"]\n").expect("parses");

        assert_eq!(grants.read().iter().collect::<Vec<_>>(), [Path::new("/a")]);
        assert_eq!(grants.write().iter().collect::<Vec<_>>(), [Path::new("/b")]);
        assert_eq!(parse("").expect("empty parses"), Grants::default());
        assert!(matches!(parse("host = []"), Err(GrantError::Parse { .. })));
        assert!(matches!(
            parse("read = \"/a\""),
            Err(GrantError::Parse { .. })
        ));
        assert!(matches!(
            parse("read = [\"/a\"]\nread = [\"/b\"]"),
            Err(GrantError::Parse { .. })
        ));
    }

    #[test]
    fn stored_folders_must_be_absolute_and_plain() {
        for (text, cause) in [
            ("read = [\"work\"]", "grant_relative"),
            ("write = [\"/a/../etc\"]", "grant_parent"),
            ("write = [\"/a/./b\"]", "grant_parent"),
        ] {
            assert_eq!(parse(text).map_err(|e| e.code()), Err(cause), "{text}");
        }
    }

    #[test]
    fn bounds_are_enforced() {
        let many = (0..=crate::MAX_FOLDERS)
            .map(|i| format!("\"/f{i}\""))
            .collect::<Vec<_>>();
        let long = format!("/{}", "p".repeat(crate::MAX_PATH_BYTES));

        assert_eq!(
            parse(&format!("read = [{}]", many.join(","))),
            Err(GrantError::Rule(GrantRule::Limit {
                cause: "read",
                limit: crate::MAX_FOLDERS
            }))
        );
        assert_eq!(
            parse(&format!("write = [{}]", many.join(","))),
            Err(GrantError::Rule(GrantRule::Limit {
                cause: "write",
                limit: crate::MAX_FOLDERS
            }))
        );
        assert!(
            parse(&format!(
                "read = [{}]",
                many.iter().skip(1).cloned().collect::<Vec<_>>().join(",")
            ))
            .is_ok()
        );
        assert_eq!(
            parse(&format!("read = [\"{long}\"]")),
            Err(GrantError::Rule(GrantRule::Limit {
                cause: "path",
                limit: crate::MAX_PATH_BYTES
            }))
        );
        assert_eq!(MAX_FILE_BYTES, 1_048_576);
    }

    fn scratch_home(name: &str) -> PathBuf {
        let home =
            std::env::temp_dir().join(format!("tack-grants-file-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("work")).expect("scratch home");
        home.canonicalize().expect("canonical")
    }

    fn file_in(home: &std::path::Path) -> GrantsFile {
        let home = home.as_os_str().to_owned();
        GrantsFile::locate("p", move |key| (key == "HOME").then(|| home.clone())).expect("locate")
    }

    #[test]
    fn a_config_path_that_cannot_be_a_folder_is_an_error_not_empty_grants() {
        let home = scratch_home("not-folder");
        fs::write(home.join(".config"), "").expect("a file where the folder goes");

        let loaded = file_in(&home).load();

        fs::remove_dir_all(&home).expect("clean up");
        assert!(matches!(loaded, Err(GrantError::Io { .. })), "{loaded:?}");
    }

    #[test]
    fn a_file_left_by_an_interrupted_grant_is_replaced() {
        let home = scratch_home("staged");
        let file = file_in(&home);
        let work = home.join("work").display().to_string();
        file.give(&[], &[], &[], &[]).expect("make the folder");
        fs::write(home.join(".config/p/.grants.toml.new"), "stale").expect("stale");

        let given = file.give(&[], &[work], &[], &[]);

        let staged_left = home.join(".config/p/.grants.toml.new").exists();
        fs::remove_dir_all(&home).expect("clean up");
        assert!(given.is_ok(), "{given:?}");
        assert!(!staged_left);
    }

    #[test]
    fn the_file_byte_bound_is_exact() {
        let home = scratch_home("bytes");
        let file = file_in(&home);
        file.give(&[], &[], &[], &[]).expect("make the folder");
        let mut text = "# padding\n".to_owned();
        text.push_str(&" ".repeat(MAX_FILE_BYTES - text.len()));

        fs::write(file.path(), &text).expect("write at the bound");
        let at = file.load();
        fs::write(file.path(), format!("{text} ")).expect("write past the bound");
        let over = file.load();

        fs::remove_dir_all(&home).expect("clean up");
        assert_eq!(at, Ok(Grants::default()));
        assert_eq!(
            over,
            Err(GrantError::Rule(GrantRule::Limit {
                cause: "file_bytes",
                limit: MAX_FILE_BYTES
            }))
        );
    }

    #[test]
    fn a_missing_folder_or_file_grants_nothing() {
        let home = scratch_home("missing");
        let file = file_in(&home);

        let no_folder = file.load();
        file.give(&[], &[], &[], &[]).expect("make the folder");
        let no_file = file.load();

        fs::remove_dir_all(&home).expect("clean up");
        assert_eq!(no_folder, Ok(Grants::default()));
        assert_eq!(no_file, Ok(Grants::default()));
    }

    #[test]
    fn a_hostile_file_or_folder_is_refused_by_name() {
        let home = scratch_home("hostile");
        let file = file_in(&home);
        let folder = home.join(".config/p");
        let work = home.join("work").display().to_string();
        file.give(&[], &[work], &[], &[]).expect("grant");
        let loose = |path: &std::path::Path, mode| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
            file.load()
        };

        let sound = file.load().map(|grants| grants.write().len());
        let loose_file = loose(&file.path(), 0o620);
        let loose_folder = (loose(&file.path(), 0o600), loose(&folder, 0o770)).1;
        loose(&folder, 0o700).expect("sound again");
        fs::rename(file.path(), home.join("elsewhere")).expect("move");
        std::os::unix::fs::symlink(home.join("elsewhere"), file.path()).expect("symlink");
        let linked = file.load();
        fs::remove_file(file.path()).expect("unlink");
        fs::create_dir(file.path()).expect("a folder where the file goes");
        let folder_file = file.load();

        fs::remove_dir_all(&home).expect("clean up");
        assert_eq!(sound, Ok(1));
        assert_eq!(loose_file, Err(GrantError::Owner));
        assert_eq!(loose_folder, Err(GrantError::Owner));
        assert_eq!(linked, Err(GrantError::Symlink));
        assert_eq!(folder_file, Err(GrantError::Symlink));
    }

    #[test]
    fn an_unreadable_file_is_an_io_error_naming_it_not_an_owner_fault() {
        let home = scratch_home("unreadable");
        let file = file_in(&home);
        file.give(&[], &[], &[], &[]).expect("make the folder");
        fs::write(file.path(), "").expect("grants");
        fs::set_permissions(file.path(), fs::Permissions::from_mode(0o000)).expect("chmod");

        let loaded = file.load().map_err(|error| error.to_string());

        fs::remove_dir_all(&home).expect("clean up");
        let shown = format!("grant_io {}: ", file.path().display());
        assert!(
            loaded
                .as_ref()
                .is_err_and(|error| error.starts_with(&shown)),
            "{loaded:?}"
        );
    }

    #[test]
    fn locate_follows_xdg_then_home() {
        let env = |xdg: Option<&'static str>| {
            move |key: &str| match key {
                "HOME" => Some(OsString::from("/home/u")),
                "XDG_CONFIG_HOME" => xdg.map(OsString::from),
                _ => None,
            }
        };

        let path = |xdg| GrantsFile::locate("filesystem", env(xdg)).map(|file| file.path());

        assert_eq!(
            path(None),
            Ok(PathBuf::from("/home/u/.config/filesystem/grants.toml"))
        );
        assert_eq!(
            path(Some("/x")),
            Ok(PathBuf::from("/x/filesystem/grants.toml"))
        );
        assert_eq!(
            path(Some("rel")),
            Ok(PathBuf::from("/home/u/.config/filesystem/grants.toml"))
        );
        assert_eq!(
            GrantsFile::locate("filesystem", |_| Some(OsString::from("rel"))),
            Err(GrantError::NoHome)
        );
        assert_eq!(
            GrantsFile::locate("filesystem", |_| None),
            Err(GrantError::NoHome)
        );

        for name in ["", "..", "a/b", "a.b"] {
            assert_eq!(
                GrantsFile::locate(name, env(None)).map_err(|e| e.code()),
                Err("grant_plugin_name"),
                "{name}"
            );
        }
    }
}
