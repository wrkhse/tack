use std::collections::HashSet;
use std::fmt;

use crate::Tool;

/// Starts a plugin named `name`.
#[must_use]
pub const fn plugin(name: &'static str) -> Plugin {
    Plugin {
        name,
        version: None,
        description: None,
        tools: Vec::new(),
    }
}

/// A plugin's definition: its name, description and tools.
pub struct Plugin {
    name: &'static str,
    version: Option<&'static str>,
    description: Option<&'static str>,
    tools: Vec<Tool>,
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

    /// Checks the definition and hands over its tools.
    ///
    /// # Errors
    ///
    /// `BuildError::DuplicateTool` names the first tool declared twice.
    pub fn into_tools(self) -> Result<Vec<Tool>, BuildError> {
        let mut seen = HashSet::new();
        if let Some(tool) = self.tools.iter().find(|tool| !seen.insert(tool.name())) {
            return Err(BuildError::DuplicateTool(tool.name()));
        }
        Ok(self.tools)
    }
}

/// A plugin definition that cannot be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// Two tools share a name.
    DuplicateTool(&'static str),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateTool(name) => write!(f, "duplicate tool `{name}`"),
        }
    }
}

impl std::error::Error for BuildError {}
