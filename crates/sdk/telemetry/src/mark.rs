use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::Id;

/// The length of a plugin's key, in bytes.
const KEY: usize = 32;

/// Tells whether two runs had the same text, without the text: a short hash
/// of it under a random key that never leaves the plugin's state folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Mark(Id);

impl Mark {
    /// The mark as hex.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// What the log keeps beside a span to match runs with one another. A sink
/// takes only spans, so none is ever given a mark.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marks {
    /// The harness's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Mark>,
    /// The arguments, whatever the order of their keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Mark>,
    /// Why the hook denied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Mark>,
}

/// Makes one plugin's marks. Another plugin's, or another machine's, never
/// match them.
pub struct Marker {
    key: [u8; KEY],
}

impl Marker {
    /// The marker of the key in `folder`, made on first use.
    pub(crate) fn load(folder: &Path) -> io::Result<Self> {
        let path = folder.join("marks.key");
        let key = match fs::read(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                create(&path)?;
                fs::read(&path)?
            }
            read => read?,
        };
        let key = key
            .try_into()
            .map_err(|_| io::Error::other(format!("{}: not a key", path.display())))?;
        Ok(Self { key })
    }

    /// The mark of `session` in `harness`.
    #[must_use]
    pub fn session(&self, harness: &str, session: &str) -> Mark {
        self.mark("session", |hash| {
            part(hash, harness);
            part(hash, session);
        })
    }

    /// The mark of a call's arguments.
    #[must_use]
    pub fn input(&self, input: &Value) -> Mark {
        self.mark("input", |hash| feed(hash, input))
    }

    /// The mark of a deny's reason.
    #[must_use]
    pub fn reason(&self, reason: &str) -> Mark {
        self.mark("reason", |hash| part(hash, reason))
    }

    fn mark(&self, field: &str, text: impl FnOnce(&mut Sha256)) -> Mark {
        let mut hash = Sha256::new();
        hash.update(self.key);
        part(&mut hash, field);
        text(&mut hash);
        let digest: [u8; 32] = hash.finalize().into();
        let (short, _) = digest.split_at(8);
        Mark(Id::of(short))
    }
}

/// The length first, so no two lists of parts join to the same bytes.
fn part(hash: &mut Sha256, text: &str) {
    hash.update(text.len().to_le_bytes());
    hash.update(text);
}

/// Hashes `value` with each object's keys in order: a harness may send the
/// same arguments in another.
fn feed(hash: &mut Sha256, value: &Value) {
    match value {
        Value::Array(items) => {
            hash.update(b"a");
            hash.update(items.len().to_le_bytes());
            for item in items {
                feed(hash, item);
            }
        }
        Value::Object(fields) => {
            hash.update(b"o");
            hash.update(fields.len().to_le_bytes());
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_unstable_by_key(|(name, _)| *name);
            for (name, field) in fields {
                part(hash, name);
                feed(hash, field);
            }
        }
        Value::String(text) => {
            hash.update(b"s");
            part(hash, text);
        }
        scalar => {
            hash.update(b"v");
            part(hash, &scalar.to_string());
        }
    }
}

/// Puts a new key at `path`, unless another process does first. The key is
/// whole before it has that name, so no one reads half of one.
fn create(path: &Path) -> io::Result<()> {
    let mut key = [0; KEY];
    getrandom::fill(&mut key).map_err(io::Error::other)?;
    let own = Id::random::<8>().ok_or_else(|| io::Error::other("no randomness"))?;
    let staged = path.with_extension(format!("{own}.new"));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?
        .write_all(&key)?;
    let linked = fs::hard_link(&staged, path);
    fs::remove_file(&staged)?;
    match linked {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::thread;

    use serde_json::{Value, json};

    use super::Marker;
    use crate::testing::Scratch;

    fn marker(scratch: &Scratch) -> Marker {
        scratch.log().marker().expect("a marker")
    }

    #[test]
    fn the_same_arguments_have_one_mark_in_any_key_order() {
        let scratch = Scratch::new("order");
        let parsed = |text: &str| serde_json::from_str::<Value>(text).expect("json");
        let mark = |text: &str| marker(&scratch).input(&parsed(text));

        let first = mark(r#"{"a": 1, "b": {"c": [1, 2], "d": null}}"#);

        assert_eq!(first, mark(r#"{"b": {"d": null, "c": [1, 2]}, "a": 1}"#));
        for other in [
            r#"{"a": 1, "b": {"c": [2, 1], "d": null}}"#,
            r#"{"a": "1", "b": {"c": [1, 2], "d": null}}"#,
            r#"{"a": 1, "b": {"c": [1, 2], "d": "null"}}"#,
            r#"{"a": 1, "b": {"c": [1, 2]}, "d": null}"#,
        ] {
            assert_ne!(first, mark(other), "{other}");
        }
    }

    #[test]
    fn a_mark_is_of_one_field_and_one_key() {
        let (scratch, other) = (Scratch::new("field"), Scratch::new("key"));
        let ours = marker(&scratch);

        assert_ne!(ours.reason("x"), ours.input(&json!("x")));
        assert_ne!(ours.session("pi", "s1"), ours.session("pis", "1"));
        assert_ne!(ours.reason("x"), marker(&other).reason("x"));
    }

    #[test]
    fn processes_that_race_to_make_the_key_agree_on_it() {
        let scratch = Scratch::new("race");
        let marks: HashSet<String> = (0..16)
            .map(|_| {
                let log = scratch.log();
                thread::spawn(move || log.marker().map(|marker| marker.reason("x")))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|made| format!("{:?}", made.join().expect("no panic").expect("a mark")))
            .collect();

        assert_eq!(marks.len(), 1);
        let files: Vec<_> = fs::read_dir(&scratch.0)
            .expect("folder")
            .map(|file| file.expect("file"))
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        let mode = files[0].metadata().expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
