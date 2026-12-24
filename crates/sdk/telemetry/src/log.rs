use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::Span;
use crate::mark::{Marker, Marks};

/// The size past which the span log is set aside and a new one begun, in
/// bytes. One earlier log is kept.
pub const MAX_SPANS: u64 = 1024 * 1024;

/// The bytes `recent` reads: about 150 spans.
const RECENT: u64 = 64 * 1024;

/// The state folder of plugin `name`, `$XDG_STATE_HOME/<name>` or
/// `~/.local/state/<name>`, from the environment `env` reads. `None`
/// without an absolute state folder or home.
#[must_use]
pub fn state_dir(name: &str, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |key| {
        env(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_STATE_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/state")))
        .map(|state| state.join(name))
}

/// A logged span and what matches it with others.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Marked {
    #[serde(flatten)]
    pub span: Span,
    #[serde(default)]
    pub marks: Marks,
}

/// One line of the log, as `Marked` reads it.
#[derive(Serialize)]
struct Line<'a> {
    #[serde(flatten)]
    span: &'a Span,
    #[serde(skip_serializing_if = "Option::is_none")]
    marks: Option<&'a Marks>,
}

/// One plugin's spans, a JSON object a line in `spans.jsonl`.
///
/// Appending is best effort: a call never fails, or waits on another
/// process, because its span could not be kept.
#[derive(Clone, Debug)]
pub struct SpanLog {
    folder: Option<PathBuf>,
}

impl SpanLog {
    /// The span log in `folder`; without one, no span is kept.
    #[must_use]
    pub const fn new(folder: Option<PathBuf>) -> Self {
        Self { folder }
    }

    /// The folder it is in, if spans are kept.
    #[must_use]
    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// Makes the marks this log keeps. `None` when it keeps no spans, or
    /// its key cannot be read or made.
    #[must_use]
    pub fn marker(&self) -> Option<Marker> {
        let folder = self.folder.as_deref()?;
        create(folder).and_then(|()| Marker::load(folder)).ok()
    }

    /// Appends `span` as one line, in one write.
    pub fn append(&self, span: &Span) {
        self.append_marked(span, &Marks::default());
    }

    /// As `append`, with `marks` beside the span.
    pub fn append_marked(&self, span: &Span, marks: &Marks) {
        if let Some(folder) = &self.folder {
            let _ = append(
                folder,
                &Line {
                    span,
                    marks: (*marks != Marks::default()).then_some(marks),
                },
            );
        }
    }

    /// The last `limit` spans `wanted` accepts, oldest first. A line that is
    /// not a span is passed over.
    ///
    /// # Errors
    ///
    /// The error reading a log that exists.
    pub fn last(&self, limit: usize, wanted: impl Fn(&Span) -> bool) -> io::Result<Vec<Span>> {
        self.last_marked(limit, |run| wanted(&run.span))
            .map(|runs| runs.into_iter().map(|run| run.span).collect())
    }

    /// As `last`, with each span's marks. No sink may be given them.
    ///
    /// # Errors
    ///
    /// The error reading a log that exists.
    pub fn last_marked(
        &self,
        limit: usize,
        wanted: impl Fn(&Marked) -> bool,
    ) -> io::Result<Vec<Marked>> {
        let Some(folder) = &self.folder else {
            return Ok(Vec::new());
        };
        let mut runs = Vec::new();
        for path in [earlier(folder), current(folder)] {
            let text = read(&path, MAX_SPANS.saturating_mul(2))?;
            runs.extend(
                text.lines()
                    .filter_map(|line| serde_json::from_str::<Marked>(line).ok())
                    .filter(&wanted),
            );
        }
        let extra = runs.len().saturating_sub(limit);
        Ok(runs.split_off(extra))
    }

    /// The spans in the last `RECENT` bytes with their marks, oldest first:
    /// little enough to read during a call. It starts again when the log is
    /// set aside.
    ///
    /// # Errors
    ///
    /// The error reading a log that exists.
    pub fn recent(&self) -> io::Result<Vec<Marked>> {
        let Some(folder) = &self.folder else {
            return Ok(Vec::new());
        };
        let text = read(&current(folder), RECENT)?;
        // The first line may have lost its start, and is then no span.
        Ok(text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect())
    }
}

fn current(folder: &Path) -> PathBuf {
    folder.join("spans.jsonl")
}

fn earlier(folder: &Path) -> PathBuf {
    folder.join("spans.1.jsonl")
}

fn create(folder: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

fn append(folder: &Path, line: &Line<'_>) -> io::Result<()> {
    let mut line = serde_json::to_vec(line)?;
    line.push(b'\n');
    create(folder)?;

    let path = current(folder);
    if fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_SPANS) {
        fs::rename(&path, earlier(folder))?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)?
        .write_all(&line)
}

/// The last `limit` bytes of the log at `path`, or nothing when there is none.
/// Two processes can both append at the cap, so a log can be a little over it.
fn read(path: &Path, limit: u64) -> io::Result<String> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let start = file.metadata()?.len().saturating_sub(limit);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::{MAX_SPANS, SpanLog, state_dir};
    use crate::testing::{Scratch, span};
    use crate::{Marks, Span};

    fn names(spans: &[Span]) -> Vec<&str> {
        spans.iter().map(|span| span.name.as_str()).collect()
    }

    #[test]
    fn the_last_spans_read_back_as_written_oldest_first() {
        let scratch = Scratch::new("last");
        let written = [span("a"), span("b"), span("c")];
        for span in &written {
            scratch.log().append(span);
        }

        let last = scratch.log().last(2, |_| true).expect("read");
        let only_a = scratch
            .log()
            .last(9, |span| span.name == "a")
            .expect("read");

        assert_eq!(last, written[1..]);
        assert_eq!(only_a, written[..1]);
        let mode = |path: PathBuf| fs::metadata(path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode(scratch.0.clone()), 0o700);
        assert_eq!(mode(scratch.0.join("spans.jsonl")), 0o600);
    }

    #[test]
    fn marks_read_back_beside_their_span_and_never_in_it() {
        let scratch = Scratch::new("marks");
        let log = scratch.log();
        let marker = log.marker().expect("a marker");
        let marks = Marks {
            session: Some(marker.session("pi", "s1")),
            input: Some(marker.input(&serde_json::json!({"text": "secret"}))),
            reason: Some(marker.reason("secret")),
        };
        let (plain, repeat) = (span("a"), span("b"));
        log.append(&plain);
        log.append_marked(&repeat, &marks);

        let read = log.recent().expect("read");
        assert_eq!(read[0].marks, Marks::default());
        assert_eq!((&read[1].span, &read[1].marks), (&repeat, &marks));
        // What sinks are given holds no mark to pass on.
        let spans = log.last(9, |_| true).expect("read");
        assert_eq!(spans, [plain, repeat]);
        let sent = serde_json::to_string(&spans).expect("json");
        assert!(!sent.contains("marks"), "{sent}");
        let kept = fs::read_to_string(scratch.0.join("spans.jsonl")).expect("log");
        assert!(kept.contains("marks") && !kept.contains("secret"), "{kept}");
    }

    #[test]
    fn recent_reads_whole_spans_from_the_end() {
        let scratch = Scratch::new("recent");
        let log = scratch.log();
        for number in 0..400 {
            log.append(&span(&format!("n{number}")));
        }

        let read = log.recent().expect("read");

        let first = 400_usize.saturating_sub(read.len());
        assert!((50..400).contains(&read.len()), "{}", read.len());
        for (run, number) in read.iter().zip(first..) {
            assert_eq!(run.span.name, format!("n{number}"));
        }
    }

    #[test]
    fn a_full_log_is_set_aside_and_still_read() {
        let scratch = Scratch::new("full");
        let log = scratch.log();
        log.append(&span("before"));
        let path = scratch.0.join("spans.jsonl");
        let mut text = fs::read_to_string(&path).expect("log");
        text.push_str(&"\n".repeat(usize::try_from(MAX_SPANS).expect("cap")));
        fs::write(&path, text).expect("fill");

        log.append(&span("after"));

        assert!(fs::metadata(&path).expect("log").len() < 1024);
        let spans = log.last(9, |_| true).expect("read");
        assert_eq!(names(&spans), ["before", "after"]);
    }

    #[test]
    fn a_torn_line_is_passed_over_and_no_folder_keeps_nothing() {
        let scratch = Scratch::new("torn");
        scratch.log().append(&span("a"));
        let path = scratch.0.join("spans.jsonl");
        let mut text = fs::read_to_string(&path).expect("log");
        text.push_str("{\"trace_id\":\"12\n");
        fs::write(&path, text).expect("tear");
        scratch.log().append(&span("b"));

        let spans = scratch.log().last(9, |_| true).expect("read");
        let nowhere = SpanLog::new(None);
        nowhere.append(&span("a"));

        assert_eq!(names(&spans), ["a", "b"]);
        assert_eq!(nowhere.last(9, |_| true).ok(), Some(Vec::new()));
    }

    #[test]
    fn the_state_folder_is_xdg_s_then_home_s_and_never_relative() {
        let of = |xdg: Option<&str>, home: Option<&str>| {
            state_dir("p", |key| match key {
                "XDG_STATE_HOME" => xdg.map(Into::into),
                "HOME" => home.map(Into::into),
                _ => None,
            })
        };

        assert_eq!(of(Some("/s"), Some("/h")), Some("/s/p".into()));
        assert_eq!(of(Some("s"), Some("/h")), Some("/h/.local/state/p".into()));
        assert_eq!(of(None, Some("h")), None);
    }
}
