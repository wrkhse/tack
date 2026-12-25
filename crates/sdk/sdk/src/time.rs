//! The time a run reads and waits on: the system's, or a test's.

use std::collections::BTreeMap;
use std::future::{self, Future, poll_fn};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::watch;

use crate::Cx;

/// Asks the runs that hold it to stop. Once asked, it stays asked.
#[derive(Clone, Debug, Default)]
pub struct Stop(watch::Sender<bool>);

impl Stop {
    /// Asks every run that holds this to stop.
    pub fn now(&self) {
        self.0.send_replace(true);
    }

    /// Whether a stop was asked for.
    #[must_use]
    pub fn asked(&self) -> bool {
        *self.0.borrow()
    }

    /// Returns once a stop is asked for.
    pub async fn wait(&self) {
        // The sender lives in `self`, so the channel cannot close.
        let _ = self.0.subscribe().wait_for(|asked| *asked).await;
    }
}

/// Where a run's time comes from.
#[derive(Clone, Debug, Default)]
pub enum Timer {
    #[default]
    System,
    Test(Arc<Paused>),
}

impl Timer {
    pub fn now(&self) -> SystemTime {
        match self {
            Self::System => SystemTime::now(),
            Self::Test(paused) => SystemTime::UNIX_EPOCH
                .checked_add(paused.lock().passed)
                .unwrap_or(SystemTime::UNIX_EPOCH),
        }
    }

    /// The time on a clock that never goes back.
    pub fn instant(&self) -> Instant {
        match self {
            Self::System => Instant::now(),
            Self::Test(paused) => {
                let since = paused.lock().passed;
                paused.began.checked_add(since).unwrap_or(paused.began)
            }
        }
    }

    /// Returns at `until`, or never for `None`.
    pub async fn sleep_until(&self, until: Option<Instant>) {
        match (self, until) {
            (Self::System, Some(until)) => tokio::time::sleep_until(until.into()).await,
            (Self::System, None) => future::pending().await,
            (Self::Test(paused), until) => {
                Sleeper {
                    paused: Arc::clone(paused),
                    until: until.map(|until| until.saturating_duration_since(paused.began)),
                    id: None,
                }
                .await;
            }
        }
    }
}

/// Time that passes only when a test says so.
#[derive(Debug)]
pub struct Paused {
    began: Instant,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    passed: Duration,
    next_id: u64,
    /// When each waiting sleeper is due, if ever.
    asleep: BTreeMap<u64, (Option<Duration>, Waker)>,
}

impl Paused {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, passed: Duration) {
        let mut state = self.lock();
        state.passed = passed;
        for (_, waker) in state.asleep.values() {
            waker.wake_by_ref();
        }
    }
}

struct Sleeper {
    paused: Arc<Paused>,
    until: Option<Duration>,
    id: Option<u64>,
}

impl Future for Sleeper {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let paused = Arc::clone(&self.paused);
        let mut state = paused.lock();
        if self.until.is_some_and(|until| until <= state.passed) {
            return Poll::Ready(());
        }
        let id = self.id.unwrap_or(state.next_id);
        if self.id.is_none() {
            state.next_id = id.saturating_add(1);
            self.id = Some(id);
        }
        state.asleep.insert(id, (self.until, cx.waker().clone()));
        Poll::Pending
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.paused.lock().asleep.remove(&id);
        }
    }
}

/// A clock a test controls, starting at the Unix epoch. Runs given its `cx`
/// sleep on it, so an hour of a task takes no time:
///
/// ```
/// # use std::time::Duration;
/// # use tack_core::Deny;
/// # use tack_plugin::{Cx, TestClock};
/// async fn beat(cx: Cx) -> Result<(), Deny> {
///     loop {
///         cx.sleep(Duration::from_secs(60)).await?;
///     }
/// }
///
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// let clock = TestClock::new();
/// let mut task = Box::pin(beat(clock.cx()));
///
/// assert_eq!(clock.run(&mut task, Duration::from_secs(3600)).await, None);
///
/// clock.cancel();
/// let ended = clock.run(&mut task, Duration::ZERO).await;
/// assert_eq!(ended, Some(Err(Deny::Cancelled)));
/// # });
/// ```
#[derive(Clone, Debug)]
pub struct TestClock {
    paused: Arc<Paused>,
    stop: Stop,
}

impl Default for TestClock {
    fn default() -> Self {
        Self::new()
    }
}

impl TestClock {
    /// A clock on which no time has passed.
    #[must_use]
    pub fn new() -> Self {
        Self {
            paused: Arc::new(Paused {
                began: Instant::now(),
                state: Mutex::default(),
            }),
            stop: Stop::default(),
        }
    }

    /// A context whose time is this clock's and which `cancel` cancels. Give
    /// it a deadline with `Cx::within`.
    #[must_use]
    pub fn cx(&self) -> Cx {
        Cx::new()
            .timed_by(Timer::Test(Arc::clone(&self.paused)))
            .stopped_by(&self.stop)
    }

    /// Cancels every context this clock gave.
    pub fn cancel(&self) {
        self.stop.now();
    }

    /// The time that has passed.
    #[must_use]
    pub fn passed(&self) -> Duration {
        self.paused.lock().passed
    }

    /// Lets `time` pass for `task`, jumping to the end of each sleep, and
    /// returns what it returned if it ended. Time passes only while the task
    /// sleeps or waits to be cancelled; for anything else, such as a file, it
    /// waits.
    pub async fn run<F: Future + Unpin>(&self, task: &mut F, time: Duration) -> Option<F::Output> {
        let end = self.passed().saturating_add(time);

        poll_fn(|cx| {
            loop {
                if let Poll::Ready(output) = Pin::new(&mut *task).poll(cx) {
                    return Poll::Ready(Some(output));
                }
                let (passed, asleep, due) = {
                    let state = self.paused.lock();
                    let due = state.asleep.values().filter_map(|(due, _)| *due).min();
                    (state.passed, !state.asleep.is_empty(), due)
                };
                match due {
                    // Due already, so another task has yet to wake.
                    Some(due) if due <= passed => return Poll::Pending,
                    Some(due) if due <= end => self.paused.set(due),
                    _ if asleep => {
                        self.paused.set(end);
                        return Poll::Ready(None);
                    }
                    _ => return Poll::Pending,
                }
            }
        })
        .await
    }
}
