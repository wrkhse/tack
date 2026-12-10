use std::collections::HashSet;
use std::fmt;

use tack_core::Isolation;

use crate::{HookHandler, Tool};

/// Starts a plugin named `name`.
#[must_use]
pub const fn plugin(name: &'static str) -> Plugin {
    Plugin {
        name,
        version: None,
        description: None,
        tools: Vec::new(),
        hooks: Vec::new(),
        isolation: None,
    }
}

/// A plugin's definition: its name, description, tools and the isolation
/// their code runs in.
pub struct Plugin {
    name: &'static str,
    version: Option<&'static str>,
    description: Option<&'static str>,
    tools: Vec<Tool>,
    hooks: Vec<HookHandler>,
    isolation: Option<Box<dyn Isolation>>,
}

impl Plugin {
    /// Describes the plugin for its help and its agents.
    #[must_use]
    pub const fn describe(mut self, description: &'static str) -> Self {
        self.description = Some(description);
        self
    }

    /// Sets the version reported by `--version` and MCP `initialize`:
    /// `.version(env!("CARGO_PKG_VERSION"))`.
    #[must_use]
    pub const fn version(mut self, version: &'static str) -> Self {
        self.version = Some(version);
        self
    }

    /// Adds tools.
    #[must_use]
    pub fn tools(mut self, tools: impl IntoIterator<Item = Tool>) -> Self {
        self.tools.extend(tools);
        self
    }

    /// Adds hook handlers: `.hooks([hook!(check_push)])`.
    #[must_use]
    pub fn hooks(mut self, hooks: impl IntoIterator<Item = HookHandler>) -> Self {
        self.hooks.extend(hooks);
        self
    }

    /// Registers where the tools' code runs: `.register(sandbox())`.
    #[must_use]
    pub fn register(mut self, isolation: impl Isolation + 'static) -> Self {
        self.isolation = Some(Box::new(isolation));
        self
    }

    /// The plugin's name.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The plugin's version.
    #[must_use]
    pub const fn version_number(&self) -> Option<&'static str> {
        self.version
    }

    /// The plugin's description.
    #[must_use]
    pub const fn description(&self) -> Option<&'static str> {
        self.description
    }

    /// Checks the definition and hands over its tools and isolation.
    ///
    /// # Errors
    ///
    /// `BuildError::DuplicateTool` names the first tool declared twice, and
    /// `BuildError::MissingSandbox` a plugin that registered no isolation;
    /// each names the plugin. Several handlers may answer one hook.
    pub fn build(self) -> Result<Built, BuildError> {
        let plugin = self.name;
        let mut seen = HashSet::new();
        if let Some(tool) = self.tools.iter().find(|tool| !seen.insert(tool.name())) {
            return Err(BuildError::DuplicateTool {
                plugin,
                tool: tool.name(),
            });
        }
        let isolation = self
            .isolation
            .ok_or(BuildError::MissingSandbox { plugin })?;

        Ok(Built {
            tools: self.tools,
            hooks: self.hooks,
            isolation,
        })
    }
}

/// A checked definition: its tools, and the isolation their code runs in.
pub struct Built {
    /// The tools, each with a distinct name.
    pub tools: Vec<Tool>,
    /// The hook handlers; several may answer one hook.
    pub hooks: Vec<HookHandler>,
    /// Where the tools' and hooks' code runs.
    pub isolation: Box<dyn Isolation>,
}

/// A plugin definition that cannot be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// Two tools of `plugin` share a name.
    DuplicateTool {
        plugin: &'static str,
        tool: &'static str,
    },
    /// `plugin` registered no isolation, so tool code would run unconfined.
    MissingSandbox { plugin: &'static str },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateTool { plugin, tool } => {
                write!(f, "{plugin}: tool {tool} declared twice")
            }
            Self::MissingSandbox { plugin } => {
                write!(f, "{plugin}: missing sandbox: add `.register(sandbox())`")
            }
        }
    }
}

impl std::error::Error for BuildError {}
