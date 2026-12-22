use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::GrantRule;

/// Maximum length of a secret's name, in bytes.
pub const MAX_SECRET_BYTES: usize = 64;

/// The name of a secret, never its value: lowercase letters, digits, `-` and
/// `_`, starting with a letter. A plugin writes one with `secret!`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SecretName(Cow<'static, str>);

impl SecretName {
    /// The name `name`, given by a user.
    ///
    /// # Errors
    ///
    /// `grant_secret` when it is no secret's name.
    pub fn new(name: String) -> Result<Self, GrantRule> {
        if plain(&name) {
            Ok(Self(Cow::Owned(name)))
        } else {
            Err(GrantRule::Secret)
        }
    }

    /// The name `name`, written in a plugin. Use `secret!`, which checks it as
    /// the plugin compiles.
    ///
    /// # Panics
    ///
    /// When it is no secret's name.
    #[must_use]
    pub const fn literal(name: &'static str) -> Self {
        assert!(
            plain(name),
            "a secret's name is lowercase letters, digits, - and _, starting with a letter"
        );
        Self(Cow::Borrowed(name))
    }

    /// The name as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SecretName {
    type Error = GrantRule;

    fn try_from(name: String) -> Result<Self, GrantRule> {
        Self::new(name)
    }
}

impl From<SecretName> for String {
    fn from(name: SecretName) -> Self {
        name.0.into_owned()
    }
}

/// Names a secret: `const GITHUB: SecretName = secret!("github");`. A name that
/// breaks the rules does not compile.
#[macro_export]
macro_rules! secret {
    ($name:literal) => {
        const { $crate::SecretName::literal($name) }
    };
}

const fn plain(name: &str) -> bool {
    let mut rest = name.as_bytes();
    if rest.len() > MAX_SECRET_BYTES {
        return false;
    }
    match rest.first() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    while let Some((byte, after)) = rest.split_first() {
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(*byte, b'-' | b'_')) {
            return false;
        }
        rest = after;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{MAX_SECRET_BYTES, SecretName};
    use crate::GrantRule;

    #[test]
    fn a_name_is_plain_and_a_refusal_does_not_quote_it() {
        assert_eq!(
            SecretName::new("git-hub_2".to_owned()),
            Ok(secret!("git-hub_2"))
        );
        for name in [
            "",
            "-w",
            "2fa",
            "GitHub",
            "a b",
            "a/b",
            &"a".repeat(MAX_SECRET_BYTES + 1),
        ] {
            assert_eq!(SecretName::new(name.to_owned()), Err(GrantRule::Secret));
        }
        // Someone may paste the value in place of the name.
        assert!(!GrantRule::Secret.to_string().contains("GitHub"));
        assert!(serde_json::from_str::<SecretName>("\"-w\"").is_err());
    }
}
