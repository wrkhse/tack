use std::future::Future;
use std::sync::Arc;

use incur::{Command, Context, Input};
use serde::Serialize;

use crate::time::Stop;
use crate::tool::Pending;
use crate::{Failure, Isolation, Task};

/// A part of tack a plugin opts into with `.register`, such as `sandbox()`
/// or `daemon()`.
pub trait Extension {
    /// What the extension is called where one of its commands clashes.
    fn name(&self) -> &'static str;

    /// Adds the extension's commands to the plugin's CLI.
    fn commands(&self, _cli: &mut Commands) {}

    /// Takes the tasks the extension runs. A worker finds each by its place
    /// here, so the order is the same on every start.
    fn tasks(&mut self) -> Vec<Task> {
        Vec::new()
    }

    /// Where the plugin's code runs, if the extension decides that.
    fn isolation(self) -> Option<Box<dyn Isolation>>
    where
        Self: Sized,
    {
        None
    }
}

impl<I: Isolation + 'static> Extension for I {
    fn name(&self) -> &'static str {
        "sandbox"
    }

    fn isolation(self) -> Option<Box<dyn Isolation>> {
        Some(Box::new(self))
    }
}

/// The commands an extension adds to the plugin's CLI. They are for people
/// and scripts: agents are not told of them.
pub struct Commands<'a> {
    owner: &'static str,
    commands: &'a mut Vec<ExtensionCommand>,
}

impl<'a> Commands<'a> {
    pub(crate) const fn of(owner: &'static str, commands: &'a mut Vec<ExtensionCommand>) -> Self {
        Self { owner, commands }
    }

    /// Adds the command `name`, which runs `handler` with its arguments and
    /// what it may do in the plugin's own process.
    pub fn add<A, T, F, Fut>(
        &mut self,
        name: &'static str,
        about: &'static str,
        handler: F,
    ) -> &mut Self
    where
        A: Input + Send + 'static,
        T: Serialize + 'static,
        F: Fn(A, Host) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<T, Failure>> + Send + 'static,
    {
        self.commands.push(ExtensionCommand {
            owner: self.owner,
            name,
            build: Box::new(move |host| {
                Command::new()
                    .description(about)
                    .mcp(false)
                    .run(move |c: Context<(), A>| {
                        let run = handler(c.options, host.clone());
                        async move {
                            run.await.map_err(|failure| {
                                incur::Error::new(failure.code().to_owned(), failure.to_string())
                            })
                        }
                    })
            }),
        });
        self
    }
}

/// One command of an extension.
pub struct ExtensionCommand {
    pub(crate) owner: &'static str,
    pub(crate) name: &'static str,
    build: Box<dyn FnOnce(Host) -> Command>,
}

impl ExtensionCommand {
    /// The command's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The command, whose handler gets `host`.
    #[must_use]
    pub fn into_command(self, host: Host) -> Command {
        (self.build)(host)
    }
}

type RunTask = Arc<dyn Fn(usize, Stop) -> Pending<Result<(), Failure>> + Send + Sync>;

/// What an extension's command may do: run the plugin's tasks, each in a
/// worker the plugin's isolation confines.
#[derive(Clone)]
pub struct Host {
    tasks: Arc<[&'static str]>,
    ready: Arc<dyn Fn() -> Result<(), Failure> + Send + Sync>,
    run: RunTask,
}

impl Host {
    /// A host of the named `tasks`: `ready` checks that they may run, and
    /// `run` runs one by its place until it ends or is asked to stop.
    pub fn new(
        tasks: impl IntoIterator<Item = &'static str>,
        ready: impl Fn() -> Result<(), Failure> + Send + Sync + 'static,
        run: impl Fn(usize, Stop) -> Pending<Result<(), Failure>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            tasks: tasks.into_iter().collect(),
            ready: Arc::new(ready),
            run: Arc::new(run),
        }
    }

    /// The names of the plugin's tasks, in order.
    #[must_use]
    pub fn tasks(&self) -> &[&'static str] {
        &self.tasks
    }

    /// Checks that the user granted what each task needs.
    ///
    /// # Errors
    ///
    /// `not_granted`, naming the first task that lacks something.
    pub fn ready(&self) -> Result<(), Failure> {
        (self.ready)()
    }

    /// Runs the task at `place` once, with the grants as they are now, until
    /// it ends or `stop` is asked for.
    ///
    /// # Errors
    ///
    /// Why its worker did not start, or how the task failed.
    pub fn run(&self, place: usize, stop: Stop) -> Pending<Result<(), Failure>> {
        (self.run)(place, stop)
    }
}
