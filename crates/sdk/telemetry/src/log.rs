use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::Span;

/// The size past which the span log is set aside and a new one begun, in
/// bytes. One earlier log is kept.
pub const MAX_SPANS: u64 = 1024 * 1024;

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

    /// Appends `span` as one line, in one write.
    pub fn append(&self, span: &Span) {
        if let Some(folder) = &self.folder {
            let _ = append(folder, span);
        }
    }

    /// The last `limit` spans `wanted` accepts, oldest first. A line that is
    /// not a span is passed over.
    ///
    /// # Errors
    ///
    /// The error reading a log that exists.
    pub fn last(&self, limit: usize, wanted: impl Fn(&Span) -> bool) -> io::Result<Vec<Span>> {
        let Some(folder) = &self.folder else {
            return Ok(Vec::new());
        };
        let mut spans = Vec::new();
        for path in [earlier(folder), current(folder)] {
            let text = read(&path)?;
            spans.extend(
                text.lines()
                    .filter_map(|line| serde_json::from_str::<Span>(line).ok())
                    .filter(&wanted),
            );
        }
        let extra = spans.len().saturating_sub(limit);
        Ok(spans.split_off(extra))
    }
}

fn current(folder: &Path) -> PathBuf {
    folder.join("spans.jsonl")
}

fn earlier(folder: &Path) -> PathBuf {
    folder.join("spans.1.jsonl")
}

fn append(folder: &Path, span: &Span) -> io::Result<()> {
    let mut line = serde_json::to_vec(span)?;
    line.push(b'\n');
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;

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

/// The log at `path`, or nothing when there is none. Two processes can both
/// append at the cap, so a little more than the cap is read.
fn read(path: &Path) -> io::Result<String> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SPANS.saturating_mul(2))
        .read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::{MAX_SPANS, SpanLog, state_dir};
    use crate::{Kind, Outcome, Running, Span, What};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let id = crate::Id::random::<8>().expect("randomness");
            Self(std::env::temp_dir().join(format!("tack-spans-{name}-{id}")))
        }

        fn log(&self) -> SpanLog {
            SpanLog::new(Some(self.0.clone()))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn span(name: &str) -> Span {
        let what = What {
            plugin: "p",
            kind: Kind::Tool,
            name,
            harness: None,
            tool: None,
        };
        Running::start(None, what)
            .expect("randomness")
            .finish(Outcome::Ok)
    }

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
