use std::collections::VecDeque;
use std::time::{Duration, SystemTime};

const FIRST_WAIT: Duration = Duration::from_secs(1);
const LONGEST_WAIT: Duration = Duration::from_mins(5);

/// A task that failed this often within `WINDOW` is not started again.
pub const MAX_FAILURES: usize = 5;

/// How far back failures count. A run this long also starts the waits over.
pub const WINDOW: Duration = Duration::from_mins(10);

/// Whether a failed task starts again, and after how long: 1 s, then twice as
/// long each time.
#[derive(Debug)]
pub struct Restarts {
    failures: VecDeque<SystemTime>,
    wait: Duration,
}

impl Default for Restarts {
    fn default() -> Self {
        Self {
            failures: VecDeque::with_capacity(MAX_FAILURES),
            wait: FIRST_WAIT,
        }
    }
}

impl Restarts {
    /// Records a run that started at `began` and failed at `now`, and returns
    /// how long to wait, or `None` to give up.
    pub fn after(&mut self, began: SystemTime, now: SystemTime) -> Option<Duration> {
        // The system's clock can be set back; that much counts as no time.
        let since = |then: SystemTime| now.duration_since(then).unwrap_or_default();
        if since(began) >= WINDOW {
            self.wait = FIRST_WAIT;
        }
        self.failures.retain(|failure| since(*failure) < WINDOW);
        self.failures.push_back(now);
        if self.failures.len() >= MAX_FAILURES {
            return None;
        }

        let wait = self.wait;
        self.wait = wait.saturating_mul(2).min(LONGEST_WAIT);
        Some(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(secs))
            .unwrap_or(SystemTime::UNIX_EPOCH)
    }

    /// The waits, in seconds, of a task that fails at once at each time.
    fn waits(failures: impl IntoIterator<Item = u64>) -> Vec<Option<u64>> {
        let mut restarts = Restarts::default();
        failures
            .into_iter()
            .map(|secs| restarts.after(at(secs), at(secs)))
            .map(|wait| wait.map(|wait| wait.as_secs()))
            .collect()
    }

    #[test]
    fn waits_double_and_the_fifth_failure_in_ten_minutes_gives_up() {
        assert_eq!(waits(0..5), [Some(1), Some(2), Some(4), Some(8), None]);
    }

    #[test]
    fn failures_older_than_the_window_do_not_count_and_the_wait_has_a_top() {
        let every_200_secs = waits((0..2400).step_by(200));

        assert_eq!(
            every_200_secs.get(7..),
            Some(&[Some(128), Some(256), Some(300), Some(300), Some(300)][..])
        );
    }

    #[test]
    fn a_run_as_long_as_the_window_starts_the_waits_over() {
        let mut restarts = Restarts::default();
        restarts.after(at(0), at(0));
        restarts.after(at(1), at(1));

        assert_eq!(restarts.after(at(10), at(610)), Some(FIRST_WAIT));
    }
}
