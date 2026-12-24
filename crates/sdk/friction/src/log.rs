use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use tack_plugin_telemetry::{Span, SpanLog};

use crate::{Entry, Report, Rule, Seen};

/// The most entries kept. Past it a new friction is dropped, and those kept
/// are still counted.
pub const MAX_ENTRIES: usize = 200;

/// The most of one entry that is read, in bytes.
const MAX_BYTES: u64 = 64 * 1024;

/// How often, and how far apart, the entries' lock is tried for. A match is
/// dropped rather than hold up the call that made it.
const TRIES: u32 = 10;
const PAUSE: Duration = Duration::from_millis(5);

/// One plugin's friction, an entry a folder in `friction` beside its spans.
#[derive(Clone, Debug)]
pub struct FrictionLog {
    folder: Option<PathBuf>,
}

impl FrictionLog {
    /// The friction kept beside `spans`; none when no span is.
    #[must_use]
    pub fn beside(spans: &SpanLog) -> Self {
        Self {
            folder: spans.folder().map(|folder| folder.join("friction")),
        }
    }

    /// Counts `span`, which `rule` matched in `version` of the plugin, in the
    /// entry of the same friction, or a new one.
    ///
    /// # Errors
    ///
    /// The error keeping it, or `WouldBlock` when others were being kept.
    pub fn record(&self, rule: &Rule, version: Option<&str>, span: &Span) -> io::Result<()> {
        let seen = Seen::new(rule, version, span);
        self.keep(Entry::new(rule, span.kind, seen)).map(|_| ())
    }

    /// Keeps `report` on `version` of `plugin`, and returns its entry's id:
    /// `None` when the log is full. The same title again is counted in the
    /// entry it already has.
    ///
    /// # Errors
    ///
    /// The error keeping it, or `WouldBlock` when others were being kept.
    pub fn report(
        &self,
        report: Report,
        plugin: &str,
        version: Option<&str>,
    ) -> io::Result<Option<String>> {
        self.keep(report.entry(plugin, version))
    }

    /// Counts `new` in the entry of the same friction, or keeps it under an
    /// id of its own. `None` when there is no room or nowhere to keep it.
    fn keep(&self, mut new: Entry) -> io::Result<Option<String>> {
        let Some(folder) = &self.folder else {
            return Ok(None);
        };
        let _lock = lock(folder)?;
        let mut entries = read(folder)?;
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.seen.is(&new.seen) && entry.title == new.title)
        {
            entry.seen.again(new.seen);
            return write(folder, entry).map(|()| Some(entry.id.clone()));
        }
        if entries.len() >= MAX_ENTRIES {
            return Ok(None);
        }
        new.id = claim(
            folder,
            &format!("{}-{}", stamp(new.seen.first_ms), slug(&new.seen.rule)),
        )?;
        write(folder, &new).map(|()| Some(new.id))
    }

    /// Every entry, oldest first. A folder that holds none is passed over.
    ///
    /// # Errors
    ///
    /// The error reading entries that exist.
    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        self.folder.as_deref().map_or_else(|| Ok(Vec::new()), read)
    }

    /// Deletes the entry named `id`, and returns whether there was one.
    ///
    /// # Errors
    ///
    /// The error deleting it, or `WouldBlock` when others were being kept.
    pub fn remove(&self, id: &str) -> io::Result<bool> {
        let Some(folder) = &self.folder else {
            return Ok(false);
        };
        // Only an id that was read back is joined to the folder's path.
        let Some(entry) = read(folder)?.into_iter().find(|entry| entry.id == id) else {
            return Ok(false);
        };
        let _lock = lock(folder)?;
        fs::remove_dir_all(folder.join(entry.id)).map(|()| true)
    }
}

fn lock(folder: &Path) -> io::Result<File> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(folder.join("lock"))?;
    for _ in 0..TRIES {
        if file.try_lock().is_ok() {
            return Ok(file);
        }
        thread::sleep(PAUSE);
    }
    Err(io::Error::from(io::ErrorKind::WouldBlock))
}

fn read(folder: &Path) -> io::Result<Vec<Entry>> {
    let found = match fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        found => found?,
    };
    let mut entries = Vec::new();
    for item in found {
        let item = item?;
        let (Ok(id), true) = (item.file_name().into_string(), item.file_type()?.is_dir()) else {
            continue;
        };
        let mut text = String::new();
        let read = File::open(item.path().join("friction.md"))
            .and_then(|file| file.take(MAX_BYTES).read_to_string(&mut text));
        if read.is_ok() {
            entries.extend(Entry::read(id, &text));
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(entries)
}

/// Writes `entry` in one step, so a reader never sees half of it.
fn write(folder: &Path, entry: &Entry) -> io::Result<()> {
    let folder = folder.join(&entry.id);
    let staged = folder.join("friction.new");
    fs::write(&staged, entry.text()?)?;
    fs::rename(&staged, folder.join("friction.md"))
}

/// Makes the folder of a new entry, and returns its id: `base`, with a number
/// when that is taken.
fn claim(folder: &Path, base: &str) -> io::Result<String> {
    for number in 1..=MAX_ENTRIES {
        let id = if number == 1 {
            base.to_owned()
        } else {
            format!("{base}-{number}")
        };
        match fs::DirBuilder::new().mode(0o700).create(folder.join(&id)) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            made => return made.map(|()| id),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// `name` as part of a folder's name.
fn slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(48)
        .collect()
}

/// `ms` since the Unix epoch as `yyyymmddhhmmss` in UTC.
fn stamp(ms: u64) -> String {
    let seconds = ms / 1000;
    let (year, month, day) = date(seconds / 86_400);
    format!(
        "{year:04}{month:02}{day:02}{:02}{:02}{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The year, month and day `days` after 1970-01-01.
fn date(mut days: u64) -> (u64, u64, u64) {
    let mut year = 1970_u64;
    let leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    // An id has four digits for its year.
    while year < 9999 {
        let Some(rest) = days.checked_sub(if leap(year) { 366 } else { 365 }) else {
            break;
        };
        (days, year) = (rest, year.saturating_add(1));
    }
    let february = if leap(year) { 29 } else { 28 };
    let mut month = 1_u64;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        let Some(rest) = days.checked_sub(length) else {
            break;
        };
        (days, month) = (rest, month.saturating_add(1));
    }
    (year, month, days.saturating_add(1))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::thread;

    use tack_plugin_telemetry::{Kind, Outcome, Span};

    use super::{FrictionLog, MAX_ENTRIES, stamp};
    use crate::testing::{Scratch, span};
    use crate::{Report, Rule, Severity};

    fn log(scratch: &Scratch) -> FrictionLog {
        FrictionLog::beside(&scratch.spans())
    }

    fn fault(code: &str) -> Span {
        span(Kind::Tool, "read", Outcome::Failed(code.to_owned()))
    }

    #[test]
    fn repeats_are_one_entry_with_a_count_until_the_version_or_code_changes() {
        let scratch = Scratch::new("count");
        let (log, rule) = (log(&scratch), Rule::plugin_faults());
        for (version, code) in [
            ("1.0", "worker_failed"),
            ("1.0", "worker_failed"),
            ("1.0", "fs_denied"),
            ("1.1", "worker_failed"),
        ] {
            log.record(&rule, Some(version), &fault(code))
                .expect("kept");
        }

        let mut found: Vec<_> = log
            .entries()
            .expect("entries")
            .into_iter()
            .map(|entry| (entry.seen.version, entry.seen.code, entry.seen.count))
            .collect();
        found.sort();

        let row = |version: &str, code: &str, count| {
            (Some(version.to_owned()), Some(code.to_owned()), count)
        };
        assert_eq!(
            found,
            [
                row("1.0", "fs_denied", 1),
                row("1.0", "worker_failed", 2),
                row("1.1", "worker_failed", 1),
            ]
        );
    }

    #[test]
    fn an_entry_is_a_frog_write_up_that_a_tool_s_name_cannot_break() {
        let scratch = Scratch::new("format");
        let mut denied = span(Kind::Hook, "ToolBefore", Outcome::Deny);
        denied.tool = Some("Ba`sh\n---\ntitle: x".to_owned());
        denied.start_ms = 1_798_036_212_000;
        log(&scratch)
            .record(&Rule::recurring_denies(3), None, &denied)
            .expect("kept");

        let entries = log(&scratch).entries().expect("entries");
        let [entry] = &entries[..] else {
            panic!("one entry: {entries:?}");
        };
        let path = scratch
            .0
            .join("friction")
            .join(&entry.id)
            .join("friction.md");
        let text = fs::read_to_string(path).expect("friction.md");

        assert_eq!(entry.id, "20261223143012-recurring-deny");
        assert_eq!(entry.severity, Severity::Minor);
        assert_eq!(entry.seen.tool, denied.tool);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "---");
        assert_eq!(
            lines[1],
            "title: \"`ToolBefore` on `Bash---title: x` keeps denying for the same reason in one session\""
        );
        assert_eq!(lines[2], "severity: \"minor\"");
        assert!(
            lines[3].starts_with("context: {\"rule\":\"recurring-deny\""),
            "{text}"
        );
        assert_eq!(lines[4], "---");
    }

    #[test]
    fn a_report_is_one_entry_per_title_with_nothing_a_terminal_obeys() {
        let scratch = Scratch::new("report");
        let log = log(&scratch);
        let report = |title: &str| Report {
            title: title.to_owned(),
            expected: "a\nb".to_owned(),
            actual: "\u{1b}[31mred\n---\n".to_owned(),
            about: Some("read".to_owned()),
            severity: Severity::Major,
            harness: None,
        };

        let first = log
            .report(report("odd\n---\u{1b}"), "p", None)
            .expect("kept");
        let again = log
            .report(report("odd\n---\u{1b}"), "p", None)
            .expect("kept");
        let other = log.report(report("other"), "p", None).expect("kept");

        assert!(first.is_some());
        assert_eq!(first, again);
        assert_ne!(first, other);
        let entries = log.entries().expect("entries");
        assert_eq!(entries.len(), 2);
        let odd = entries
            .iter()
            .find(|entry| Some(&entry.id) == first.as_ref())
            .expect("the first");
        assert_eq!((odd.title.as_str(), odd.seen.count), ("odd ---", 2));
        assert_eq!(odd.severity, Severity::Major);
        assert_eq!(
            odd.body,
            "## Expected Behavior\n\na\nb\n\n## Current Behavior\n\n[31mred\n---"
        );
    }

    #[test]
    fn remove_deletes_one_entry_and_never_a_path() {
        let scratch = Scratch::new("remove");
        let (log, rule) = (log(&scratch), Rule::plugin_faults());
        log.record(&rule, None, &fault("a")).expect("kept");
        log.record(&rule, None, &fault("b")).expect("kept");
        let ids: Vec<String> = log
            .entries()
            .expect("entries")
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        fs::write(scratch.0.join("friction.md"), "x").expect("beside");

        for path in ["..", ".", "", "lock", "/"] {
            assert!(!log.remove(path).expect("nothing to remove"), "{path}");
        }
        assert!(log.remove(&ids[0]).expect("removed"));
        assert!(!log.remove(&ids[0]).expect("gone"));

        let left = log.entries().expect("entries");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].id, ids[1]);
        assert!(scratch.0.join("friction.md").exists());
    }

    #[test]
    fn a_full_log_still_counts_what_it_holds() {
        let scratch = Scratch::new("full");
        let (log, rule) = (log(&scratch), Rule::plugin_faults());
        for number in 0..=MAX_ENTRIES {
            log.record(&rule, None, &fault(&format!("code_{number}")))
                .expect("kept");
        }
        log.record(&rule, None, &fault("code_0")).expect("kept");

        let entries = log.entries().expect("entries");

        assert_eq!(entries.len(), MAX_ENTRIES);
        let first = entries
            .iter()
            .find(|entry| entry.seen.code.as_deref() == Some("code_0"));
        assert_eq!(first.map(|entry| entry.seen.count), Some(2));
    }

    #[test]
    fn processes_that_record_at_once_share_one_entry() {
        let scratch = Scratch::new("race");
        let kept = (0..8)
            .map(|_| {
                let log = log(&scratch);
                thread::spawn(move || {
                    log.record(&Rule::plugin_faults(), None, &fault("a"))
                        .is_ok()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|run| run.join().ok().filter(|kept| *kept))
            .count();

        let entries = log(&scratch).entries().expect("entries");

        assert_eq!(entries.len(), 1);
        assert_eq!(usize::try_from(entries[0].seen.count).ok(), Some(kept));
    }

    #[test]
    fn a_stamp_is_the_utc_date_and_time() {
        assert_eq!(stamp(0), "19700101000000");
        assert_eq!(stamp(951_782_399_000), "20000228235959");
        assert_eq!(stamp(951_782_400_000), "20000229000000");
        assert_eq!(stamp(1_798_761_599_000), "20261231235959");
        assert_eq!(stamp(4_107_542_400_000), "21000301000000");
    }
}
