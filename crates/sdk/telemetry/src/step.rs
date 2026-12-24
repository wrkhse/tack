use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::span::{clipped, elapsed_us, now_ms};

/// The most steps one run keeps: the first to end.
pub const MAX_STEPS: usize = 32;

/// The most content a step keeps, in characters.
pub const MAX_CONTENT: usize = 2000;

/// A finished part of a run, before it is a span of the run's trace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    /// When it began, in milliseconds since the Unix epoch.
    pub start_ms: u64,
    pub duration_us: u64,
    /// What the plugin chose to say of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
}

impl Step {
    /// The step within the limits, whoever made it.
    pub(crate) fn clipped(self) -> Self {
        Self {
            name: clipped(&self.name),
            content: self.content.as_deref().map(content),
            ..self
        }
    }
}

/// The steps of one run, shared by all that add to it.
#[derive(Clone, Debug, Default)]
pub struct Steps(Arc<Mutex<Vec<Step>>>);

impl Steps {
    /// Takes the steps that have ended, in that order.
    #[must_use]
    pub fn take(&self) -> Vec<Step> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn add(&self, step: Step) {
        let mut steps = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if steps.len() < MAX_STEPS {
            steps.push(step);
        }
    }
}

/// A step that ends when this is dropped.
#[derive(Debug)]
#[must_use = "the step ends when this is dropped"]
pub struct OpenStep {
    step: Step,
    began: Instant,
    steps: Option<Steps>,
}

impl OpenStep {
    /// Starts the clock on the step `name`, kept in `steps` if given.
    pub fn new(name: &str, steps: Option<Steps>) -> Self {
        Self {
            step: Step {
                name: clipped(name),
                start_ms: now_ms(),
                duration_us: 0,
                content: None,
            },
            began: Instant::now(),
            steps,
        }
    }

    /// Keeps `text` with the step, up to `MAX_CONTENT` characters, in place
    /// of any before it. The log and every sink get it, so give it nothing the
    /// user would not want sent there.
    pub fn content(mut self, text: impl AsRef<str>) -> Self {
        self.step.content = Some(content(text.as_ref()));
        self
    }
}

impl Drop for OpenStep {
    fn drop(&mut self) {
        if let Some(steps) = &self.steps {
            steps.add(Step {
                duration_us: elapsed_us(self.began),
                ..self.step.clone()
            });
        }
    }
}

fn content(text: &str) -> String {
    text.chars().take(MAX_CONTENT).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{MAX_CONTENT, MAX_STEPS, OpenStep, Step, Steps};
    use crate::testing::span;
    use crate::{Kind, MAX_NAME};

    #[test]
    fn a_step_ends_when_dropped_and_is_taken_once() {
        let steps = Steps::default();
        let outer = OpenStep::new("outer", Some(steps.clone()));
        drop(
            OpenStep::new("inner", Some(steps.clone()))
                .content("a")
                .content("b"),
        );
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(steps.take().len(), 1);
        drop(outer);

        let taken = steps.take();

        assert_eq!(taken.len(), 1);
        assert_eq!(
            (taken[0].name.as_str(), &taken[0].content),
            ("outer", &None)
        );
        assert!(taken[0].duration_us >= 5_000, "{taken:?}");
        assert!(taken[0].start_ms > 1_700_000_000_000, "{taken:?}");
        assert_eq!(steps.take(), []);
    }

    #[test]
    fn a_run_keeps_its_first_steps_and_a_step_the_start_of_its_content() {
        let steps = Steps::default();
        for at in 0..=MAX_STEPS {
            let long = "é".repeat(MAX_CONTENT + 1);
            drop(OpenStep::new(&at.to_string(), Some(steps.clone())).content(long));
        }

        let taken = steps.take();

        assert_eq!(taken.len(), MAX_STEPS);
        assert_eq!(taken[0].name, "0");
        assert_eq!(taken[0].content, Some("é".repeat(MAX_CONTENT)));
    }

    #[test]
    fn a_step_is_a_span_below_its_run_s_and_no_longer_than_the_limits() {
        let mut run = span("read");
        run.harness = Some("pi".to_owned());
        let step = Step {
            name: "é".repeat(MAX_NAME + 1),
            start_ms: 7,
            duration_us: 9,
            content: Some("é".repeat(MAX_CONTENT + 1)),
        };

        let below = run.step(step).expect("randomness");

        assert_eq!(below.trace_id, run.trace_id);
        assert_eq!(below.parent_id, Some(run.span_id.clone()));
        assert_ne!(below.span_id, run.span_id);
        assert_eq!((below.kind, below.harness), (Kind::Step, run.harness));
        assert_eq!((below.start_ms, below.duration_us), (7, 9));
        assert_eq!(below.name, "é".repeat(MAX_NAME));
        assert_eq!(below.content, Some("é".repeat(MAX_CONTENT)));
    }
}
