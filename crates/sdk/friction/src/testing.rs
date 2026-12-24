use std::fs;
use std::path::PathBuf;

use tack_plugin_telemetry::{Kind, Outcome, Running, Span, SpanLog, Trace, What};

/// A folder of a test's own, removed after it.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let trace = Trace::new_root().expect("randomness");
        Self(std::env::temp_dir().join(format!("tack-friction-{name}-{}", trace.id())))
    }

    pub fn spans(&self) -> SpanLog {
        SpanLog::new(Some(self.0.clone()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn span(kind: Kind, name: &str, outcome: Outcome) -> Span {
    let what = What {
        plugin: "p",
        kind,
        name,
        harness: Some("pi"),
        tool: None,
    };
    Running::start(None, what)
        .expect("randomness")
        .finish(outcome)
}
