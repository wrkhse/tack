//! Keeps each task running until it ends, gives up, or is asked to stop.

use tack_plugin::{Cx, Failure, Host, Stop};
use tokio::task::JoinSet;

use crate::restart::{MAX_FAILURES, Restarts, WINDOW};

/// Runs every task of `host` until each has ended or `stop` is asked for. One
/// that gives up leaves the others running.
///
/// # Errors
///
/// `daemon_failed`, once every task has ended, when any gave up.
pub async fn run(host: &Host, stop: &Stop) -> Result<(), Failure> {
    let mut tasks = JoinSet::new();
    for (place, name) in host.tasks().iter().copied().enumerate() {
        let cx = Cx::new().stopped_by(stop);
        let (host, stop) = (host.clone(), stop.clone());
        tasks.spawn(async move { keep(name, &cx, || host.run(place, stop.clone())).await });
    }

    let mut result = Ok(());
    while let Some(ended) = tasks.join_next().await {
        let ended = ended.unwrap_or_else(|error| Err(Failure::new("daemon_failed", error)));
        result = result.and(ended);
    }
    result
}

/// Runs the task `name` through `run`, again after each failure, for as long
/// as `Restarts` allows.
async fn keep<F>(name: &str, cx: &Cx, mut run: impl FnMut() -> F) -> Result<(), Failure>
where
    F: Future<Output = Result<(), Failure>>,
{
    let mut restarts = Restarts::default();
    loop {
        let began = cx.now();
        eprintln!("task {name} started");
        let failure = match run().await {
            Ok(()) => {
                eprintln!("task {name} finished");
                return Ok(());
            }
            // One that stops as asked ends with `cancelled`.
            Err(failure) if cx.is_cancelled() => {
                eprintln!("task {name} stopped: {failure}");
                return Ok(());
            }
            Err(failure) => failure,
        };

        let Some(wait) = restarts.after(began, cx.now()) else {
            let minutes = WINDOW.as_secs().div_euclid(60);
            let why =
                format!("task {name} failed {MAX_FAILURES} times in {minutes} minutes: {failure}");
            eprintln!("{why}");
            return Err(Failure::new("daemon_failed", why));
        };
        let secs = wait.as_secs();
        eprintln!("task {name} failed, starts again in {secs}s: {failure}");
        if cx.sleep(wait).await.is_err() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use tack_plugin::TestClock;

    use super::*;

    const HOUR: Duration = Duration::from_hours(1);

    /// Runs a task that ends each run as `ended` says for its number, for an
    /// hour, and returns when each run began and how it all ended. The clock
    /// cancels during the run numbered `cancel_at`.
    fn kept(
        ended: impl Fn(usize) -> Result<(), Failure>,
        cancel_at: Option<usize>,
    ) -> (Vec<u64>, Option<Result<(), Failure>>) {
        let clock = TestClock::new();
        let cx = clock.cx();
        let began = RefCell::new(Vec::new());
        let run = || {
            let nth = began.borrow().len();
            began.borrow_mut().push(clock.passed().as_secs());
            if cancel_at == Some(nth) {
                clock.cancel();
            }
            std::future::ready(ended(nth))
        };
        let result = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
            .block_on(clock.run(&mut Box::pin(keep("t", &cx, run)), HOUR));
        (began.into_inner(), result)
    }

    #[test]
    fn a_failing_task_starts_again_after_longer_and_longer_until_it_is_given_up() {
        let (began, result) = kept(|_| Err(Failure::new("worker_failed", "boom")), None);

        assert_eq!(began, [0, 1, 3, 7, 15]);
        assert_eq!(
            result,
            Some(Err(Failure::new(
                "daemon_failed",
                "task t failed 5 times in 10 minutes: worker_failed boom"
            )))
        );
    }

    #[test]
    fn a_task_that_ends_is_not_started_again() {
        let ended = |nth| match nth {
            0 => Err(Failure::new("worker_failed", "boom")),
            _ => Ok(()),
        };

        assert_eq!(kept(ended, None), (vec![0, 1], Some(Ok(()))));
    }

    #[test]
    fn a_failure_once_asked_to_stop_is_a_stop() {
        let ended = |_| Err(Failure::new("worker_failed", "killed"));

        assert_eq!(kept(ended, Some(1)), (vec![0, 1], Some(Ok(()))));
    }
}
