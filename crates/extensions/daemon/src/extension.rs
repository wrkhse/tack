use std::future::Future;

use tack_core::{Deny, Need};
use tack_plugin::{Commands, Cx, Extension, Failure, Host, Stop, Task};
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::supervisor;

/// The daemon a plugin registers: `.register(daemon().task(run))`.
#[must_use]
pub const fn daemon() -> Daemon {
    Daemon {
        tasks: Vec::new(),
        needs: Vec::new(),
    }
}

/// Runs each task in a sandboxed worker of its own for as long as the
/// `daemon` command runs, and starts again one that fails.
pub struct Daemon {
    tasks: Vec<Task>,
    needs: Vec<Need>,
}

impl Daemon {
    /// Adds the long-running task `run`. It ends by returning `Ok`; on an
    /// error, or a panic, it starts again after a while.
    #[must_use]
    pub fn task<F, Fut>(mut self, run: F) -> Self
    where
        F: Fn(Cx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Deny>> + Send + 'static,
    {
        self.tasks.push(Task::new(run));
        self
    }

    /// Declares what the tasks need. Until the user grants it, the daemon does
    /// not start.
    #[must_use]
    pub fn needs(mut self, needs: impl IntoIterator<Item = Need>) -> Self {
        self.needs = needs.into_iter().collect();
        self
    }
}

impl Extension for Daemon {
    fn name(&self) -> &'static str {
        "daemon"
    }

    fn commands(&self, cli: &mut Commands<'_>) {
        cli.add("daemon", "Run the plugin's tasks until stopped", run);
    }

    fn tasks(&mut self) -> Vec<Task> {
        std::mem::take(&mut self.tasks)
            .into_iter()
            .map(|task| task.needs(self.needs.iter().copied()))
            .collect()
    }
}

/// Runs the tasks until each has ended, or until Ctrl-C or `SIGTERM`.
async fn run((): (), host: Host) -> Result<&'static str, Failure> {
    host.ready()?;
    let mut interrupt = listen(SignalKind::interrupt())?;
    let mut terminate = listen(SignalKind::terminate())?;
    let stop = Stop::default();
    let mut tasks = Box::pin(supervisor::run(&host, &stop));

    tokio::select! {
        ended = &mut tasks => return ended.map(|()| "finished"),
        _ = interrupt.recv() => {}
        _ = terminate.recv() => {}
    }
    stop.now();
    tasks.await.map(|()| "stopped")
}

fn listen(kind: SignalKind) -> Result<Signal, Failure> {
    signal(kind).map_err(|error| Failure::new("daemon_failed", error))
}
