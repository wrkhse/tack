use std::collections::HashSet;
use std::fmt;

use tack_core::{HookName, Isolation};
use tack_plugin_friction::Rule;
use tack_plugin_telemetry::Sink;

use crate::extension::{Commands, Extension, ExtensionCommand};
use crate::{HookHandler, Task, Tool};

/// The commands every plugin has, which no tool of its own can be named as.
const RESERVED: [&str; 7] = [
    "friction",
    "friction-log",
    "grant",
    "install",
    "logs",
    "skills",
    "telemetry",
];

/// Starts a plugin named `name`.
#[must_use]
pub const fn plugin(name: &'static str) -> Plugin {
    Plugin {
        name,
        version: None,
        description: None,
        tools: Vec::new(),
        hooks: Vec::new(),
        sinks: Vec::new(),
        rules: Vec::new(),
        commands: Vec::new(),
        tasks: Vec::new(),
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
    sinks: Vec<Box<dyn Sink>>,
    rules: Vec<Rule>,
    commands: Vec<ExtensionCommand>,
    tasks: Vec<Task>,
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

    /// Sends the plugin's spans to `sinks` beside its log, until its user
    /// chooses others: `.telemetry([file("~/traces.jsonl")])`.
    #[must_use]
    pub fn telemetry(mut self, sinks: impl IntoIterator<Item = Box<dyn Sink>>) -> Self {
        self.sinks.extend(sinks);
        self
    }

    /// Holds the plugin's runs to `rules` beside the default ones, each in
    /// place of a default of the same name:
    /// `.friction([Rule::repeated_calls(5).except("wait")])`.
    #[must_use]
    pub fn friction(mut self, rules: impl IntoIterator<Item = Rule>) -> Self {
        self.rules.extend(rules);
        self
    }

    /// Registers an extension: `.register(sandbox())` for where the plugin's
    /// code runs, `.register(daemon().task(run))` for a long-running task.
    #[must_use]
    pub fn register(mut self, mut extension: impl Extension) -> Self {
        extension.commands(&mut Commands::of(extension.name(), &mut self.commands));
        self.tasks.extend(extension.tasks());
        self.isolation = extension.isolation().or(self.isolation);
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
    /// `BuildError::ReservedTool` names the first tool named as a command every
    /// plugin has, `BuildError::DuplicateTool` the first tool declared twice,
    /// `BuildError::DuplicateHook` the first hook answered twice,
    /// `BuildError::DuplicateCommand` the first extension command whose name
    /// is taken, and
    /// `BuildError::MissingSandbox` a plugin that registered no isolation;
    /// each names the plugin.
    pub fn build(self) -> Result<Built, BuildError> {
        let plugin = self.name;
        if let Some(refused) = self.reserved().or_else(|| self.duplicate()) {
            return Err(refused);
        }
        let isolation = self
            .isolation
            .ok_or(BuildError::MissingSandbox { plugin })?;

        Ok(Built {
            tools: self.tools,
            hooks: self.hooks,
            sinks: self.sinks,
            rules: self.rules,
            commands: self.commands,
            tasks: self.tasks,
            isolation,
        })
    }
}

impl Plugin {
    /// The first tool named as a command every plugin has.
    fn reserved(&self) -> Option<BuildError> {
        self.tools
            .iter()
            .find(|tool| RESERVED.contains(&tool.command_name().as_str()))
            .map(|tool| BuildError::ReservedTool {
                plugin: self.name,
                tool: tool.name(),
            })
    }

    /// The first tool declared twice, else the first hook answered twice.
    fn duplicate(&self) -> Option<BuildError> {
        let plugin = self.name;
        let tool = first_repeat(self.tools.iter().map(Tool::name))
            .map(|tool| BuildError::DuplicateTool { plugin, tool });
        tool.or_else(|| {
            first_repeat(self.hooks.iter().map(HookHandler::hook))
                .map(|hook| BuildError::DuplicateHook { plugin, hook })
        })
        .or_else(|| self.taken())
    }

    /// The first extension command whose name tack, a tool or an earlier
    /// extension has.
    fn taken(&self) -> Option<BuildError> {
        self.commands
            .iter()
            .enumerate()
            .find_map(|(place, command)| {
                let first = self.owner(command.name, place)?;
                Some(BuildError::DuplicateCommand {
                    plugin: self.name,
                    command: command.name,
                    owners: [first, format!("extension {}", command.owner)],
                })
            })
    }

    /// What has the command `name` before the extension command at `place`.
    fn owner(&self, name: &str, place: usize) -> Option<String> {
        if RESERVED.contains(&name) {
            return Some("tack".to_owned());
        }
        let tool = self.tools.iter().find(|tool| tool.command_name() == name);
        let mut earlier = self.commands.iter().take(place);

        tool.map(|tool| format!("tool {}", tool.name()))
            .or_else(|| {
                earlier
                    .find(|command| command.name == name)
                    .map(|command| format!("extension {}", command.owner))
            })
    }
}

/// The first item `items` yields a second time.
fn first_repeat<T: Eq + std::hash::Hash + Copy>(items: impl IntoIterator<Item = T>) -> Option<T> {
    let mut seen = HashSet::new();
    items.into_iter().find(|item| !seen.insert(*item))
}

/// A checked definition: its tools, and the isolation their code runs in.
pub struct Built {
    /// The tools, each with a distinct name.
    pub tools: Vec<Tool>,
    /// The hook handlers, each answering a distinct hook.
    pub hooks: Vec<HookHandler>,
    /// Where its spans go beside its log.
    pub sinks: Vec<Box<dyn Sink>>,
    /// Its own friction rules.
    pub rules: Vec<Rule>,
    /// The commands its extensions add, each with a distinct name.
    pub commands: Vec<ExtensionCommand>,
    /// The tasks its daemon runs.
    pub tasks: Vec<Task>,
    /// Where the tools' and hooks' code runs.
    pub isolation: Box<dyn Isolation>,
}

/// A plugin definition that cannot be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuildError {
    /// A tool of `plugin` has the name of a command every plugin has.
    ReservedTool {
        plugin: &'static str,
        tool: &'static str,
    },
    /// Two tools of `plugin` share a name.
    DuplicateTool {
        plugin: &'static str,
        tool: &'static str,
    },
    /// Two handlers of `plugin` answer the same hook.
    DuplicateHook {
        plugin: &'static str,
        hook: HookName,
    },
    /// Two `owners` in `plugin` have a command of the same name.
    DuplicateCommand {
        plugin: &'static str,
        command: &'static str,
        owners: [String; 2],
    },
    /// `plugin` registered no isolation, so tool code would run unconfined.
    MissingSandbox { plugin: &'static str },
}

impl BuildError {
    /// The plugin, and what is wrong with it.
    fn parts(&self) -> (&'static str, String) {
        match self {
            Self::ReservedTool { plugin, tool } => (
                plugin,
                format!("tool {tool} has the name of a command every plugin has"),
            ),
            Self::DuplicateTool { plugin, tool } => (plugin, format!("tool {tool} declared twice")),
            Self::DuplicateHook { plugin, hook } => (plugin, format!("hook {hook} answered twice")),
            Self::DuplicateCommand {
                plugin,
                command,
                owners: [first, second],
            } => (
                plugin,
                format!("command {command} is both {first}'s and {second}'s"),
            ),
            Self::MissingSandbox { plugin } => (
                plugin,
                "missing sandbox: add `.register(sandbox())`".to_owned(),
            ),
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (plugin, problem) = self.parts();
        write!(f, "{plugin}: {problem}")
    }
}

impl std::error::Error for BuildError {}
