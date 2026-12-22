use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::choice::replace;
use crate::{Id, Sink, SinkError, Span, SpanLog};

/// How long an export waits before it reads the log, so that a burst of
/// calls is one export.
const DELAY: Duration = Duration::from_secs(1);

/// How long a sink has to take one batch.
const LIMIT: Duration = Duration::from_secs(30);

/// The most spans a sink is given at once.
const BATCH: usize = 512;

/// Sends the spans in a log to sinks, each span once unless a sink fails.
///
/// One export runs at a time and one more waits its turn, across processes.
/// The waiting one has not read the log yet, so a call that finds it there
/// needs no export of its own.
#[derive(Clone, Debug)]
pub struct Exporter {
    log: SpanLog,
    delay: Duration,
    limit: Duration,
}

/// How far one sink has got.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Progress {
    /// The last span it took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<Id>,
    /// Why it took no more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
}

/// What is left to send to one sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// How many logged spans it has not taken.
    pub waiting: usize,
    /// Why its last export stopped, if it failed.
    pub failed: Option<String>,
}

impl Exporter {
    /// Exports from `log`.
    #[must_use]
    pub const fn new(log: SpanLog) -> Self {
        Self {
            log,
            delay: DELAY,
            limit: LIMIT,
        }
    }

    /// Whether a span just logged needs an export started for it.
    #[must_use]
    pub fn needed(&self) -> bool {
        self.log.folder().is_some_and(|folder| {
            lock_file(folder, "export.wait").is_ok_and(|wait| wait.try_lock().is_ok())
        })
    }

    /// Sends every span not yet taken to each of `sinks`, which is asked for
    /// once the export's turn comes. Does nothing while another export waits.
    ///
    /// # Errors
    ///
    /// The error reading the log or keeping progress. A failing sink is not
    /// one: `status` tells of it.
    pub fn run(&self, sinks: impl FnOnce() -> Vec<Arc<dyn Sink>>) -> io::Result<()> {
        let Some(folder) = self.log.folder() else {
            return Ok(());
        };
        let wait = lock_file(folder, "export.wait")?;
        if wait.try_lock().is_err() {
            return Ok(());
        }
        thread::sleep(self.delay);
        let turn = lock_file(folder, "export.turn")?;
        turn.lock()?;
        drop(wait);

        let spans = self.log.last(usize::MAX, |_| true)?;
        let mut progress = load(folder);
        for sink in sinks() {
            let reached = progress.entry(sink.name()).or_default();
            self.feed(&sink, unsent(&spans, reached), reached);
            replace(&folder.join("sinks.json"), &serde_json::to_vec(&progress)?)?;
        }
        Ok(())
    }

    /// What is left to send to the sink named `name`.
    ///
    /// # Errors
    ///
    /// The error reading the log.
    pub fn status(&self, name: &str) -> io::Result<Status> {
        let spans = self.log.last(usize::MAX, |_| true)?;
        let reached = self
            .log
            .folder()
            .and_then(|folder| load(folder).remove(name))
            .unwrap_or_default();
        Ok(Status {
            waiting: unsent(&spans, &reached).len(),
            failed: reached.failed,
        })
    }

    /// Gives `sink` the `spans` in batches until one fails. It runs in a
    /// thread, so one that hangs or panics does not hold up the others.
    fn feed(&self, sink: &Arc<dyn Sink>, spans: &[Span], reached: &mut Progress) {
        let batches: Vec<Vec<Span>> = spans.chunks(BATCH).map(<[Span]>::to_vec).collect();
        let sink = Arc::clone(sink);
        let (answer, answers) = sync_channel(1);
        let sending = thread::spawn(move || {
            for batch in batches {
                let sent = sink
                    .send(&batch)
                    .map(|()| batch.last().map(|span| span.span_id.clone()));
                let failed = sent.is_err();
                if answer.send(sent).is_err() || failed {
                    return;
                }
            }
        });

        let failed = loop {
            match answers.recv_timeout(self.limit) {
                Ok(Ok(last)) => reached.last = last,
                Ok(Err(error)) => break Some(error),
                Err(RecvTimeoutError::Timeout) => {
                    let limit = format!("took a batch for over {}s", self.limit.as_secs());
                    break Some(SinkError::new("sink_timeout", limit));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    break sending
                        .join()
                        .err()
                        .map(|_| SinkError::new("sink_panicked", "while taking a batch"));
                }
            }
        };
        reached.failed = failed.map(|error| error.to_string());
    }
}

/// The `spans` after the last one `reached` names: all of them when it names
/// none, or one the log no longer holds.
fn unsent<'a>(spans: &'a [Span], reached: &Progress) -> &'a [Span] {
    spans
        .iter()
        .rposition(|span| Some(&span.span_id) == reached.last.as_ref())
        .and_then(|at| spans.get(at..)?.split_first())
        .map_or(spans, |(_, rest)| rest)
}

fn load(folder: &Path) -> BTreeMap<String, Progress> {
    std::fs::read(folder.join("sinks.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn lock_file(folder: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(folder.join(name))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use super::{BATCH, Exporter, Status, lock_file};
    use crate::testing::{Scratch, span};
    use crate::{Sink, SinkError, Span};

    /// Keeps the names of the spans it takes, unless told to fail.
    #[derive(Default)]
    struct Kept {
        names: Mutex<Vec<String>>,
        fails: AtomicBool,
    }

    impl Sink for Kept {
        fn name(&self) -> String {
            "kept".to_owned()
        }

        fn send(&self, spans: &[Span]) -> Result<(), SinkError> {
            if self.fails.load(Ordering::SeqCst) {
                return Err(SinkError::new("sink_down", "for a test"));
            }
            let names = spans.iter().map(|span| span.name.clone());
            self.names.lock().expect("lock").extend(names);
            Ok(())
        }
    }

    struct Panics;

    impl Sink for Panics {
        fn name(&self) -> String {
            "panics".to_owned()
        }

        fn send(&self, _: &[Span]) -> Result<(), SinkError> {
            std::panic::panic_any("a sink's own fault")
        }
    }

    struct Hangs;

    impl Sink for Hangs {
        fn name(&self) -> String {
            "hangs".to_owned()
        }

        fn send(&self, _: &[Span]) -> Result<(), SinkError> {
            thread::sleep(Duration::from_secs(60));
            Ok(())
        }
    }

    fn exporter(scratch: &Scratch) -> Exporter {
        Exporter {
            log: scratch.log(),
            delay: Duration::ZERO,
            limit: Duration::from_millis(200),
        }
    }

    fn taken(kept: &Kept) -> Vec<String> {
        kept.names.lock().expect("lock").clone()
    }

    #[test]
    fn each_span_is_sent_once_and_again_only_when_the_sink_failed() {
        let scratch = Scratch::new("once");
        let (exporter, kept) = (exporter(&scratch), Arc::new(Kept::default()));
        let run = || {
            exporter.run(|| vec![kept.clone()]).expect("run");
        };
        scratch.log().append(&span("a"));
        scratch.log().append(&span("b"));

        run();
        run();
        assert_eq!(taken(&kept), ["a", "b"]);

        kept.fails.store(true, Ordering::SeqCst);
        scratch.log().append(&span("c"));
        run();
        let down = Status {
            waiting: 1,
            failed: Some("sink_down for a test".to_owned()),
        };
        assert_eq!(exporter.status("kept").ok(), Some(down));

        kept.fails.store(false, Ordering::SeqCst);
        run();
        assert_eq!(taken(&kept), ["a", "b", "c"]);
        let done = Status {
            waiting: 0,
            failed: None,
        };
        assert_eq!(exporter.status("kept").ok(), Some(done));
    }

    #[test]
    fn more_than_a_batch_arrives_whole_and_in_order() {
        let scratch = Scratch::new("batches");
        let kept = Arc::new(Kept::default());
        let names: Vec<String> = (0..=BATCH).map(|i| i.to_string()).collect();
        for name in &names {
            scratch.log().append(&span(name));
        }

        exporter(&scratch).run(|| vec![kept.clone()]).expect("run");

        assert_eq!(taken(&kept), names);
    }

    #[test]
    fn a_sink_that_panics_or_hangs_is_named_and_holds_up_no_other() {
        let scratch = Scratch::new("faulty");
        let (exporter, kept) = (exporter(&scratch), Arc::new(Kept::default()));
        scratch.log().append(&span("a"));

        exporter
            .run(|| vec![Arc::new(Panics), Arc::new(Hangs), kept.clone()])
            .expect("run");

        let failed = |name: &str| exporter.status(name).expect("status").failed;
        assert_eq!(taken(&kept), ["a"]);
        assert_eq!(
            failed("panics").as_deref(),
            Some("sink_panicked while taking a batch")
        );
        assert!(failed("hangs").is_some_and(|text| text.starts_with("sink_timeout")));
    }

    #[test]
    fn an_export_waits_its_turn_and_a_second_waiting_one_gives_up() {
        let scratch = Scratch::new("turns");
        let (exporter, kept) = (exporter(&scratch), Arc::new(Kept::default()));
        scratch.log().append(&span("a"));
        assert!(exporter.needed());
        let turn = lock_file(&scratch.0, "export.turn").expect("turn");
        turn.lock().expect("lock");

        let waiting = {
            let (exporter, kept) = (exporter.clone(), kept.clone());
            thread::spawn(move || exporter.run(|| vec![kept]))
        };
        while exporter.needed() {
            thread::sleep(Duration::from_millis(5));
        }
        exporter
            .run(|| vec![Arc::new(Panics)])
            .expect("gives up at once");
        scratch.log().append(&span("b"));
        drop(turn);
        waiting.join().expect("no panic").expect("run");

        assert_eq!(taken(&kept), ["a", "b"]);
        assert_eq!(exporter.status("panics").ok().and_then(|s| s.failed), None);
    }
}
