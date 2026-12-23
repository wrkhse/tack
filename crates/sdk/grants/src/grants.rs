use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use tack_core::{GrantRule, Grants};

use crate::GrantError;

/// `grants` with folders, programs and hosts added, as given to `grant
/// --read`, `--write`, `--exec` and `--host`: `~` expands to `home`, each folder must be an
/// existing folder and each program an existing file. Symlinks are resolved,
/// so the grant names the real path.
///
/// # Errors
///
/// `grant_relative`, `grant_parent`, `grant_missing`, `grant_not_folder`
/// or `grant_not_file` naming the path, `grant_io` when it cannot be
/// resolved for another reason, `grant_host` for what is no host name, and
/// `grant_limit` past the bounds.
pub fn give(
    grants: &Grants,
    home: &Path,
    read: &[String],
    write: &[String],
    exec: &[String],
    hosts: &[String],
) -> Result<Grants, GrantError> {
    let folder = |raw: &str| resolve(home, raw);

    Ok(Grants::new(
        added(grants.read(), read, folder)?,
        added(grants.write(), write, folder)?,
        added(grants.exec(), exec, |raw| resolve_program(home, raw))?,
    )?
    .with_hosts(grants.hosts().iter().chain(hosts).cloned().collect())?)
}

/// `grants` without the folders, programs and hosts the same `grant` arguments
/// give. A path that no longer exists is matched as written, and one not
/// granted is no error.
///
/// # Errors
///
/// `grant_relative`, `grant_parent` or `grant_limit` naming the path, and
/// `grant_host` for what is no host name.
pub fn take(
    grants: &Grants,
    home: &Path,
    read: &[String],
    write: &[String],
    exec: &[String],
    hosts: &[String],
) -> Result<Grants, GrantError> {
    let mut kept = grants.hosts().clone();
    for host in hosts {
        Grants::check_host(host)?;
        kept.remove(host);
    }

    Ok(Grants::new(
        removed(grants.read(), home, read)?,
        removed(grants.write(), home, write)?,
        removed(grants.exec(), home, exec)?,
    )?
    .with_hosts(kept)?)
}

fn added(
    granted: &BTreeSet<PathBuf>,
    raws: &[String],
    resolve: impl Fn(&str) -> Result<PathBuf, GrantError>,
) -> Result<BTreeSet<PathBuf>, GrantError> {
    let mut paths = granted.clone();
    for raw in raws {
        paths.insert(resolve(raw)?);
    }
    Ok(paths)
}

fn removed(
    granted: &BTreeSet<PathBuf>,
    home: &Path,
    raws: &[String],
) -> Result<BTreeSet<PathBuf>, GrantError> {
    let mut paths = granted.clone();
    for raw in raws {
        let given = expand(home, raw);
        Grants::check_folder(&given)?;
        if let Ok(real) = given.canonicalize() {
            paths.remove(&real);
        }
        paths.remove(&given);
    }
    Ok(paths)
}

fn resolve_program(home: &Path, raw: &str) -> Result<PathBuf, GrantError> {
    let given = expand(home, raw);
    Grants::check_folder(&given)?;
    let program = given.canonicalize().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => GrantRule::folder("grant_missing", &given).into(),
        _ => GrantError::io(&given, &error),
    })?;
    if !program.is_file() {
        return Err(GrantRule::folder("grant_not_file", &program).into());
    }
    Ok(program)
}

/// `raw` with a leading `~` expanded to `home`.
fn expand(home: &Path, raw: &str) -> PathBuf {
    match raw.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(raw),
    }
}

fn resolve(home: &Path, raw: &str) -> Result<PathBuf, GrantError> {
    let given = expand(home, raw);

    Grants::check_folder(&given)?;

    let folder = given.canonicalize().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => GrantRule::folder("grant_missing", &given).into(),
        _ => GrantError::io(&given, &error),
    })?;

    if !folder.is_dir() {
        return Err(GrantRule::folder("grant_not_folder", &folder).into());
    }

    Grants::check_folder(&folder)?;
    Ok(folder)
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

    #[test]
    fn a_tilde_expands_to_home_only_at_the_start() {
        let home = scratch("tilde");
        let work = home.join("work");

        let given = give(
            &Grants::default(),
            &home,
            &["~".to_owned()],
            &["~/work".to_owned(), "~//work".to_owned()],
            &[],
            &[],
        )
        .expect("tilde folders");

        assert_eq!(given.read().iter().collect::<Vec<_>>(), [&home]);
        assert_eq!(given.write().iter().collect::<Vec<_>>(), [&work]);
        assert_eq!(
            give(
                &Grants::default(),
                &home,
                &["~work".to_owned()],
                &[],
                &[],
                &[]
            )
            .map_err(|error| error.code()),
            Err("grant_relative")
        );

        fs::remove_dir_all(&home).expect("clean up");
    }

    #[test]
    fn a_folder_that_cannot_be_resolved_is_an_io_error_not_missing() {
        use std::os::unix::fs::PermissionsExt;

        let home = scratch("locked");
        let locked = home.join("locked");
        fs::create_dir_all(locked.join("inside")).expect("folders");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("chmod");
        let inside = locked.join("inside");

        let given = give(
            &Grants::default(),
            &home,
            &[inside.display().to_string()],
            &[],
            &[],
            &[],
        );

        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("chmod");
        fs::remove_dir_all(&home).expect("clean up");
        let shown = format!("grant_io {}: ", inside.display());
        assert!(
            given
                .as_ref()
                .is_err_and(|error| error.to_string().starts_with(&shown)),
            "{given:?}"
        );
    }
}
