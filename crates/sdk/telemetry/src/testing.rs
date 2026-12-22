use std::fs;
use std::path::PathBuf;

use crate::{Id, Kind, Outcome, Running, Span, SpanLog, What};

/// A folder of a test's own, removed after it.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let id = Id::random::<8>().expect("randomness");
        Self(std::env::temp_dir().join(format!("tack-spans-{name}-{id}")))
    }

    pub fn log(&self) -> SpanLog {
        SpanLog::new(Some(self.0.clone()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn span(name: &str) -> Span {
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
