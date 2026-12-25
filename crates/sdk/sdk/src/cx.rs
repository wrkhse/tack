use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use tack_core::Deny;
use tack_plugin_telemetry::{OpenStep, Steps};

use crate::time::{Stop, Timer};

/// The context a handler or task runs with: its call, its time and its trace.
/// What it may reach it takes as a `Capability`.
#[derive(Clone, Debug, Default)]
pub struct Cx {
    call: Call,
    steps: Option<Steps>,
    timer: Timer,
    deadline: Option<Instant>,
    stop: Option<Stop>,
}

impl Cx {
    /// A context for one call.
    #[must_use]
    pub const fn new() -> Self {
        Self::of(Call { project: None })
    }

    /// A context for `call`.
    #[must_use]
    pub const fn of(call: Call) -> Self {
        Self {
            call,
            steps: None,
            timer: Timer::System,
            deadline: None,
            stop: None,
        }
    }

    /// The context, keeping each `span` in `steps`. Without this, none is
    /// kept.
    #[must_use]
    pub fn keeping(self, steps: &Steps) -> Self {
        Self {
            steps: Some(steps.clone()),
            ..self
        }
    }

    /// The context, with `limit` left before its deadline.
    #[must_use]
    pub fn within(self, limit: Duration) -> Self {
        Self {
            deadline: self.timer.instant().checked_add(limit),
            ..self
        }
    }

    /// The context, cancelled once `stop` is asked for.
    #[must_use]
    pub fn stopped_by(self, stop: &Stop) -> Self {
        Self {
            stop: Some(stop.clone()),
            ..self
        }
    }

    /// The context, on `timer`'s time.
    pub(crate) fn timed_by(self, timer: Timer) -> Self {
        Self { timer, ..self }
    }

    /// The time. A test's clock starts at the Unix epoch.
    #[must_use]
    pub fn now(&self) -> SystemTime {
        self.timer.now()
    }

    /// How long the run has before its deadline, past which it has failed.
    /// `None` for a task, which has no deadline.
    #[must_use]
    pub fn time_left(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(self.timer.instant()))
    }

    /// Whether the run should end: its deadline passed, or its daemon is
    /// stopping.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.time_left() == Some(Duration::ZERO) || self.stop.as_ref().is_some_and(Stop::asked)
    }

    /// Returns once `is_cancelled`. A run then has a moment to finish before
    /// its worker is killed.
    pub async fn cancelled(&self) {
        let stopped = async {
            match &self.stop {
                Some(stop) => stop.wait().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = stopped => {}
            () = self.timer.sleep_until(self.deadline) => {}
        }
    }

    /// Waits for `time`: `cx.sleep(MINUTE).await?` in a loop ends a task
    /// when it is cancelled.
    ///
    /// # Errors
    ///
    /// `Cancelled`, as soon as the run is cancelled.
    pub async fn sleep(&self, time: Duration) -> Result<(), Deny> {
        let until = self.timer.instant().checked_add(time);
        tokio::select! {
            biased;
            () = self.cancelled() => Err(Deny::Cancelled),
            () = self.timer.sleep_until(until) => Ok(()),
        }
    }

    /// What the call is part of.
    #[must_use]
    pub const fn call(&self) -> &Call {
        &self.call
    }

    /// Times a step of this call, such as one request, until what this returns
    /// is dropped: `let _ocr = cx.span("ocr");`. It is a child span in the
    /// call's trace. A call that is killed keeps none.
    ///
    /// `cx.span("ocr").end(result)` ends it with a `Result`, which it returns:
    /// a deny makes it a failed step.
    ///
    /// It holds only its name, times and a deny's code. `cx.span("poll").content(text)` adds
    /// `text`, which goes to every sink.
    pub fn span(&self, name: &str) -> OpenStep {
        OpenStep::new(name, self.steps.clone())
    }
}

/// What a call is part of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// The folder the session works in, or a command was run in. It needs no
    /// grant to be named: the sandbox keeps a worker from asking the operating
    /// system for it. `None` when it cannot be read or is not UTF-8.
    pub project: Option<PathBuf>,
}
