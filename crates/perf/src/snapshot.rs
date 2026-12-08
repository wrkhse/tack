//! A snapshot file: `key = value` lines of whole numbers, sorted, with a
//! tolerance for how far a measured value may move from the committed one.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

/// Measured values by key.
pub type Values = BTreeMap<String, u64>;

/// How far a value may move before the check fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tolerance {
    Exact,
    /// Per mille of the committed value, either way.
    PerMille(u64),
}

impl Tolerance {
    fn allows(self, committed: u64, measured: u64) -> bool {
        let moved = committed.abs_diff(measured);
        match self {
            Self::Exact => moved == 0,
            Self::PerMille(limit) => {
                u128::from(moved).saturating_mul(1000)
                    <= u128::from(committed).saturating_mul(u128::from(limit))
            }
        }
    }
}

/// One snapshot file and the tolerance each of its keys gets.
pub struct Snapshot {
    pub file: &'static str,
    pub header: &'static str,
    pub tolerance: fn(&str) -> Tolerance,
}

/// A difference the check reports.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Moved {
        key: String,
        committed: u64,
        measured: u64,
        allowed: bool,
    },
    Added {
        key: String,
        measured: u64,
    },
    Removed {
        key: String,
        committed: u64,
    },
}

impl Change {
    /// Whether the check passes with this change.
    #[must_use]
    pub const fn allowed(&self) -> bool {
        matches!(self, Self::Moved { allowed: true, .. })
    }
}

/// Whether the check passes with every one of `changes`.
#[must_use]
pub fn passes(changes: &[Change]) -> bool {
    changes.iter().all(Change::allowed)
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Moved {
                key,
                committed,
                measured,
                allowed,
            } => {
                let verdict = if *allowed {
                    "within tolerance"
                } else {
                    "OUT OF TOLERANCE"
                };
                write!(f, "{key}: {committed} -> {measured} ({verdict})")
            }
            Self::Added { key, measured } => write!(f, "{key}: new, {measured}"),
            Self::Removed { key, committed } => write!(f, "{key}: gone, was {committed}"),
        }
    }
}

impl Snapshot {
    /// Every key whose measured value differs from the committed one.
    #[must_use]
    pub fn compare(&self, committed: &Values, measured: &Values) -> Vec<Change> {
        let mut changes = Vec::new();
        for (key, &value) in measured {
            match committed.get(key) {
                None => changes.push(Change::Added {
                    key: key.clone(),
                    measured: value,
                }),
                Some(&old) if old != value => changes.push(Change::Moved {
                    key: key.clone(),
                    committed: old,
                    measured: value,
                    allowed: (self.tolerance)(key).allows(old, value),
                }),
                Some(_) => {}
            }
        }
        for (key, &old) in committed {
            if !measured.contains_key(key) {
                changes.push(Change::Removed {
                    key: key.clone(),
                    committed: old,
                });
            }
        }
        changes
    }

    /// The file's text for `values`.
    #[must_use]
    pub fn render(&self, values: &Values) -> String {
        let mut text = String::new();
        for line in self.header.lines() {
            let _ = writeln!(text, "# {line}");
        }
        for (key, value) in values {
            let _ = writeln!(text, "{key} = {value}");
        }
        text
    }

    /// The committed values in `folder`.
    ///
    /// # Errors
    ///
    /// The read failing, or a line that is not `key = number`.
    pub fn read(&self, folder: &Path) -> io::Result<Values> {
        parse(&fs::read_to_string(folder.join(self.file))?)
    }

    /// Writes `values` to this snapshot's file in `folder`.
    ///
    /// # Errors
    ///
    /// The write failing.
    pub fn write(&self, folder: &Path, values: &Values) -> io::Result<()> {
        fs::create_dir_all(folder)?;
        fs::write(folder.join(self.file), self.render(values))
    }
}

fn parse(text: &str) -> io::Result<Values> {
    let mut values = Values::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parsed = line
            .split_once(" = ")
            .and_then(|(key, value)| Some((key.to_owned(), value.parse().ok()?)));
        let (key, value) = parsed.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("not key = number: {line}"),
            )
        })?;
        values.insert(key, value);
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot {
            file: "t.toml",
            header: "test",
            tolerance: |key| {
                if key.ends_with("instructions") {
                    Tolerance::PerMille(10)
                } else {
                    Tolerance::Exact
                }
            },
        }
    }

    fn values(pairs: &[(&str, u64)]) -> Values {
        pairs
            .iter()
            .map(|&(key, value)| (key.to_owned(), value))
            .collect()
    }

    #[test]
    fn one_percent_passes_and_more_fails() {
        let committed = values(&[("a.instructions", 1000)]);
        let at_limit = snapshot().compare(&committed, &values(&[("a.instructions", 1010)]));
        let over = snapshot().compare(&committed, &values(&[("a.instructions", 989)]));
        assert!(at_limit.iter().all(Change::allowed), "{at_limit:?}");
        assert!(!over.iter().all(Change::allowed), "{over:?}");
    }

    #[test]
    fn exact_keys_fail_on_any_move_and_added_or_removed_keys_fail() {
        let committed = values(&[("a.total_bytes", 10), ("gone", 1)]);
        let changes = snapshot().compare(&committed, &values(&[("a.total_bytes", 11), ("new", 2)]));
        assert_eq!(changes.len(), 3);
        assert!(
            changes.iter().all(|change| !change.allowed()),
            "{changes:?}"
        );
    }

    #[test]
    fn a_rendered_file_parses_back() {
        let measured = values(&[("b", 2), ("a", 1)]);
        let text = snapshot().render(&measured);
        assert_eq!(text, "# test\na = 1\nb = 2\n");
        assert_eq!(parse(&text).ok(), Some(measured));
        assert!(parse("a = x").is_err());
    }

    #[test]
    fn a_tolerance_holds_up_to_its_limit_either_way() {
        let percent = Tolerance::PerMille(10);
        assert!(percent.allows(1000, 1010) && percent.allows(1000, 990));
        assert!(!percent.allows(1000, 1011) && !percent.allows(1000, 989));
        assert!(Tolerance::Exact.allows(5, 5) && !Tolerance::Exact.allows(5, 6));
        assert!(Tolerance::PerMille(0).allows(0, 0) && !Tolerance::PerMille(1000).allows(0, 1));
    }

    #[test]
    fn changes_read_as_what_moved() {
        let moved = |allowed| Change::Moved {
            key: "k".to_owned(),
            committed: 1,
            measured: 2,
            allowed,
        };
        assert_eq!(moved(true).to_string(), "k: 1 -> 2 (within tolerance)");
        assert_eq!(moved(false).to_string(), "k: 1 -> 2 (OUT OF TOLERANCE)");
        let added = Change::Added {
            key: "k".to_owned(),
            measured: 2,
        };
        let removed = Change::Removed {
            key: "k".to_owned(),
            committed: 1,
        };
        assert_eq!(added.to_string(), "k: new, 2");
        assert_eq!(removed.to_string(), "k: gone, was 1");
        assert!(
            moved(true).allowed()
                && !moved(false).allowed()
                && !added.allowed()
                && !removed.allowed()
        );
        assert_eq!(
            snapshot().compare(&values(&[("a", 1)]), &values(&[("a", 1)])),
            []
        );
    }

    #[test]
    fn the_check_passes_only_when_every_change_is_allowed() {
        let moved = |allowed| Change::Moved {
            key: "k".to_owned(),
            committed: 1,
            measured: 2,
            allowed,
        };
        assert!(passes(&[]));
        assert!(passes(&[moved(true), moved(true)]));
        assert!(!passes(&[moved(true), moved(false)]));
    }

    #[test]
    fn a_written_snapshot_reads_back() {
        let dir =
            std::env::temp_dir().join(format!("tack-perf-test-snapshot-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let measured = values(&[("a.instructions", 7)]);
        snapshot()
            .write(&dir.join("new"), &measured)
            .expect("written");
        assert_eq!(snapshot().read(&dir.join("new")).expect("read"), measured);
        assert!(snapshot().read(&dir).is_err());
        fs::remove_dir_all(dir).expect("clean up");
    }
}
