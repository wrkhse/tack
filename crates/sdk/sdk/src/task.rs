use std::future::Future;

use serde::Serialize;
use tack_core::{Deny, Need};

use crate::Cx;
use crate::tool::Pending;

type Handler = Box<dyn Fn(Cx) -> Pending<Result<(), Deny>> + Send + Sync>;

/// A long-running function of a plugin, which its daemon runs in a worker of
/// its own.
pub struct Task {
    name: &'static str,
    needs: Vec<Need>,
    handler: Handler,
}

impl Task {
    /// A task named after its function, `run`.
    #[must_use]
    pub fn new<F, Fut>(run: F) -> Self
    where
        F: Fn(Cx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Deny>> + Send + 'static,
    {
        let path = std::any::type_name::<F>();
        Self {
            // Only ever shown: a task is told apart by its place.
            name: path.rsplit("::").next().unwrap_or(path),
            needs: Vec::new(),
            handler: Box::new(move |cx| Box::pin(run(cx))),
        }
    }

    /// Declares what the task needs.
    #[must_use]
    pub fn needs(mut self, needs: impl IntoIterator<Item = Need>) -> Self {
        self.needs = needs.into_iter().collect();
        self
    }

    /// The task's name, as its function is named.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What the task needs.
    #[must_use]
    pub fn required(&self) -> &[Need] {
        &self.needs
    }

    /// Runs the task. Only a worker calls this.
    pub fn call(&self, cx: Cx) -> Pending<Result<(), Deny>> {
        (self.handler)(cx)
    }
}

/// Why an extension's command or a task failed: a code, and a message that
/// starts with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Failure {
    code: String,
    message: String,
}

impl Failure {
    /// A failure named `code`, because of `reason`.
    #[must_use]
    pub fn new(code: &str, reason: impl std::fmt::Display) -> Self {
        Self {
            code: code.to_owned(),
            message: format!("{code} {reason}"),
        }
    }

    /// A failure whose `message` already starts with `code`.
    #[must_use]
    pub const fn named(code: String, message: String) -> Self {
        Self { code, message }
    }

    /// The machine-readable name of the failure.
    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }
}

impl From<Deny> for Failure {
    fn from(deny: Deny) -> Self {
        Self::named(deny.code().to_owned(), deny.to_string())
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}
