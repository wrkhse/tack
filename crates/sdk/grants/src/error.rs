use std::fmt;
use std::io::ErrorKind;

use tack_core::GrantRule;

/// Why grants could not be located, loaded, given or saved.
///
/// `Display` starts with a stable name (`grant_symlink`, `grant_owner`,
/// `grant_limit`, ...); the fields carry the detail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrantError {
    /// No absolute home folder to find the config folder in.
    NoHome,
    /// The plugin's name cannot name a config folder.
    PluginName { name: String },
    /// `grants.toml` is a symlink or not a regular file.
    Symlink,
    /// `grants.toml` or its folder is not owned by this user, or is writable
    /// by group or other.
    Owner,
    /// A grant breaks a folder rule or a bound.
    Rule(GrantRule),
    /// `grants.toml` is not one well-formed grants document.
    Parse { reason: String },
    /// Reading, writing or resolving `path` failed for another reason.
    Io {
        path: String,
        kind: ErrorKind,
        reason: String,
    },
}

impl GrantError {
    /// The stable name of the refusal.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoHome => "grant_no_home",
            Self::PluginName { .. } => "grant_plugin_name",
            Self::Symlink => "grant_symlink",
            Self::Owner => "grant_owner",
            Self::Rule(rule) => rule.code(),
            Self::Parse { .. } => "grant_parse",
            Self::Io { .. } => "grant_io",
        }
    }
}

impl fmt::Display for GrantError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();

        match self {
            Self::NoHome | Self::Symlink | Self::Owner => f.write_str(code),
            Self::PluginName { name } => write!(f, "{code} {name:?}"),
            Self::Rule(rule) => rule.fmt(f),
            Self::Parse { reason } => write!(f, "{code}: {reason}"),
            Self::Io { path, reason, .. } => write!(f, "{code} {path}: {reason}"),
        }
    }
}

impl std::error::Error for GrantError {}

impl GrantError {
    /// The I/O `error` met at `path`.
    #[must_use]
    pub fn io(path: &std::path::Path, error: &std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            kind: error.kind(),
            reason: error.to_string(),
        }
    }
}

impl From<GrantRule> for GrantError {
    fn from(rule: GrantRule) -> Self {
        Self::Rule(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_error_shows_its_name_and_detail() {
        let cases = [
            (GrantError::NoHome, "grant_no_home"),
            (
                GrantError::PluginName {
                    name: "a/b".to_owned(),
                },
                "grant_plugin_name \"a/b\"",
            ),
            (GrantError::Symlink, "grant_symlink"),
            (GrantError::Owner, "grant_owner"),
            (
                GrantError::Rule(GrantRule::Limit {
                    cause: "path",
                    limit: 9,
                }),
                "grant_limit path 9",
            ),
            (
                GrantError::Parse {
                    reason: "bad".to_owned(),
                },
                "grant_parse: bad",
            ),
            (
                GrantError::Rule(GrantRule::folder(
                    "grant_missing",
                    std::path::Path::new("/x"),
                )),
                "grant_missing /x",
            ),
            (
                GrantError::Io {
                    path: "/x".to_owned(),
                    kind: ErrorKind::Other,
                    reason: "broken".to_owned(),
                },
                "grant_io /x: broken",
            ),
        ];

        for (error, shown) in cases {
            assert_eq!(error.to_string(), shown);
        }
    }
}
