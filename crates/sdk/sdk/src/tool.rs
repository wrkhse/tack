use std::future::Future;

use incur::{Command, Context, Schema};
use serde::de::DeserializeOwned;
use tack_core::{Content, Deny, Need};

use crate::Cx;

/// One tool of a plugin: its name, what it needs, and its handler.
pub struct Tool {
    name: &'static str,
    needs: Vec<Need>,
    command: Command,
}

impl Tool {
    /// A tool named `name` that runs `handler` with arguments of type `A`.
    /// Prefer the `tool!` macro, which names the tool after its function.
    #[must_use]
    pub fn new<A, F, Fut>(name: &'static str, handler: F) -> Self
    where
        A: Schema + DeserializeOwned + 'static,
        F: Fn(A, Cx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Content, Deny>> + Send + 'static,
    {
        let command = Command::new().run(move |c: Context<(), A>| {
            let call = handler(c.options, Cx::new());
            async move { call.await.map_err(|deny| incur_error(&deny)) }
        });
        Self {
            name,
            needs: Vec::new(),
            command,
        }
    }

    /// Declares what the tool needs.
    #[must_use]
    pub fn needs(mut self, needs: impl IntoIterator<Item = Need>) -> Self {
        self.needs = needs.into_iter().collect();
        self
    }

    /// Describes the tool for its help and its agents.
    #[must_use]
    pub fn describe(mut self, description: &'static str) -> Self {
        self.command = self.command.description(description);
        self
    }

    /// The tool's name, as its function is named.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What the tool needs.
    #[must_use]
    pub fn required(&self) -> &[Need] {
        &self.needs
    }

    /// The tool's command-line name: its name in kebab case.
    #[must_use]
    pub fn command_name(&self) -> String {
        self.name.replace('_', "-")
    }

    /// The tool as an incur command.
    #[must_use]
    pub fn into_command(self) -> Command {
        self.command
    }
}

fn incur_error(deny: &Deny) -> incur::Error {
    incur::Error::new(deny.code(), deny.to_string())
}

/// A tool named after its handler function: `tool!(write_file)`.
#[macro_export]
macro_rules! tool {
    ($handler:ident) => {
        $crate::Tool::new(::core::stringify!($handler), $handler)
    };
}
