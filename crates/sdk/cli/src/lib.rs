//! Serves a plugin as an incur CLI: each granted tool is a command, beside
//! `grant`, `logs`, `telemetry`, `friction`, `skills add` and `install`. The CLI is the front;
//! each call runs in a worker, the plugin binary started again through the
//! plugin's isolation.

mod friction;
mod grant;
mod hooks;
mod install;
mod manifest;
mod origin;
mod skills;
mod spans;
mod tasks;
mod telemetry;
#[cfg(test)]
mod testing;
mod worker;

use std::fmt;
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::Arc;

use incur::Cli;
use incur::mcp::{Discovery, Mcp};
use tack_plugin::{BuildError, Built, Isolation, Plugin, Refused, Tool};
use tack_plugin_friction::FrictionLog;
use tack_plugin_grants::{GrantError, GrantsFile};
use tack_plugin_telemetry::{SpanLog, state_dir};

use friction::{FRICTION_LOG, Friction};
use manifest::{Homes, HookInfo, Manifest, ToolInfo};
use spans::Recorder;
use telemetry::Outlet;

pub use hooks::{HOOK_FLAG, MAX_LOG};
pub use telemetry::EXPORT_FLAG;
pub use worker::{MAX_MESSAGE, MAX_WORKERS, WORKER_FLAG};

/// The argument that only checks the definition: `tack build` runs the
/// built plugin with it, and a failed check exits 1 naming the problem.
pub const CHECK_FLAG: &str = "--tack-check";

/// The plugin as a CLI, with `grant`, `logs`, `telemetry`, `friction`, `skills`,
/// `install` and its granted tools. Each call leaves a span in `spans`.
///
/// Each tool whose needs the grants in `file` meet is a command. A call
/// checks its arguments here, then runs in a worker the plugin's isolation
/// confines to the grants. `friction_log` is a tool of every plugin, and runs
/// here. `--mcp` serves the same tools over stdio MCP, each listed by its
/// command name with its full schema; `grant` is not served there, so an agent
/// cannot widen its own grants, nor are `logs`, `telemetry`, `friction`,
/// `skills`, `install` and the commands of extensions.
///
/// # Errors
///
/// `ServeError::Build` when the definition is invalid, and
/// `ServeError::Grants` when the grants file is refused.
pub fn cli(plugin: Plugin, file: &GrantsFile, spans: SpanLog) -> Result<Cli, ServeError> {
    let mut cli = Cli::new(plugin.name()).sync(false);
    let (name, version, description) =
        (plugin.name(), plugin.version_number(), plugin.description());

    if let Some(version) = plugin.version_number() {
        cli = cli.version(version);
    }
    if let Some(description) = plugin.description() {
        cli = cli.description(description);
    }

    let Built {
        tools,
        hooks,
        sinks,
        rules,
        commands,
        tasks,
        isolation,
    } = plugin.build()?;
    let isolation: Arc<dyn Isolation> = isolation.into();
    let grants = file.load()?;
    let manifest = Arc::new(Manifest {
        name,
        version,
        description,
        tools: tools
            .iter()
            .map(|tool| ToolInfo::new(tool, grants.allows(tool.required())))
            .collect(),
        hooks: HookInfo::of(&hooks),
        homes: Homes::locate(file, |key| std::env::var_os(key)),
    });
    let outlet = Outlet::new(spans.clone(), sinks, file.clone());
    let friction = Friction::new(spans.clone(), rules, version);
    let recorder = Recorder::new(name, outlet.clone(), friction);
    let friction_log = friction::tool(FrictionLog::beside(&spans), recorder.clone(), name, version);
    let refused = recorder.refused();
    let host = tasks::host(name, &tasks, file.clone(), Arc::clone(&isolation));
    let forward = worker::Front::forward(isolation, &grants, &tools, recorder);

    cli = cli.mcp(mcp(&tools, Arc::clone(&refused)));

    for (tool, info) in tools.into_iter().zip(&manifest.tools) {
        if info.granted {
            let command = tool.command_name();
            cli = cli.command(command, tool.into_command(forward.clone(), refused.clone()));
        }
    }

    for command in commands {
        cli = cli.command(command.name(), command.into_command(host.clone()));
    }

    Ok(cli
        .command("grant", grant::command(file.clone()))
        .command("friction-log", friction_log)
        .command("friction", friction::command(FrictionLog::beside(&spans)))
        .command("logs", spans::command(spans))
        .command("telemetry", telemetry::command(outlet))
        .group(skills::group(Arc::clone(&manifest)))
        .command("install", install::command(manifest)))
}

/// How the granted commands are served over MCP. There incur refuses arguments
/// before a command's middleware, which reports those from the command line.
fn mcp(tools: &[Tool], refused: Refused) -> Mcp {
    let names: Vec<_> = tools.iter().map(Tool::name).chain([FRICTION_LOG]).collect();

    Mcp::new()
        .discovery(Discovery::Direct)
        .on_invalid_input(move |tool, meta| {
            if let Some(name) = names.iter().find(|name| **name == tool) {
                refused(name, meta);
            }
        })
}

/// The running plugin binary's absolute path, as skills and native plugins
/// name it.
fn binary() -> Result<PathBuf, incur::Error> {
    std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|error| incur::Error::new("binary_unknown", format!("binary_unknown {error}")))
}

/// Runs the plugin with the process arguments, then exits with its code.
///
/// Started with `CHECK_FLAG`, it checks the definition, names the hooks a
/// harness lacks, and exits. Started
/// with `WORKER_FLAG`, it is a worker: it runs one call from
/// standard input and replies on standard output. Otherwise it is the CLI,
/// with the grants in its config folder.
///
/// # Errors
///
/// The `ServeError`, before anything runs.
pub fn serve(plugin: Plugin) -> Result<(), ServeError> {
    let first = std::env::args_os().nth(1);
    if first.as_deref().is_some_and(|arg| arg == CHECK_FLAG) {
        return check(plugin);
    }
    if let Some(internal) = Internal::parse(first.as_deref()) {
        return internal.run(plugin);
    }

    let file = GrantsFile::locate(plugin.name(), |key| std::env::var_os(key))?;

    let spans = SpanLog::new(state_dir(plugin.name(), |key| std::env::var_os(key)));

    cli(plugin, &file, spans)?.serve();
    Ok(())
}

/// Checks the definition, and names on standard output each hook a harness
/// has no event for, as `missing-hook <line>`; `tack build` warns with them.
fn check(plugin: Plugin) -> Result<(), ServeError> {
    let name = plugin.name();
    let Built { hooks, .. } = plugin.build()?;
    for line in hooks::missing(name, &hooks) {
        println!("missing-hook {line}");
    }
    Ok(())
}

/// A run of the plugin binary that only tack starts: a worker, a hook, or an
/// export of its spans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Internal {
    Worker,
    Hook,
    Export,
}

impl Internal {
    fn parse(first: Option<&std::ffi::OsStr>) -> Option<Self> {
        match first?.to_str()? {
            WORKER_FLAG => Some(Self::Worker),
            HOOK_FLAG => Some(Self::Hook),
            EXPORT_FLAG => Some(Self::Export),
            _ => None,
        }
    }

    fn run(self, plugin: Plugin) -> Result<(), ServeError> {
        match self {
            Self::Worker => {
                let Built {
                    tools,
                    hooks,
                    tasks,
                    ..
                } = plugin.build()?;
                // `Stdin` has a buffer of its own, and its lock cannot move to
                // the thread that watches a task's input.
                io::stdin()
                    .as_fd()
                    .try_clone_to_owned()
                    .map(|input| io::BufReader::new(File::from(input)))
                    .and_then(|input| {
                        worker::serve(&tools, &hooks, &tasks, input, io::stdout().lock())
                    })
                    .map_err(|error| ServeError::Failed {
                        code: "worker_failed",
                        reason: error.to_string(),
                    })
            }
            Self::Hook => {
                let mut args = std::env::args_os().skip(2);
                let (harness, hook) = (args.next(), args.next());
                hooks::serve(plugin, harness.as_deref(), hook.as_deref())
            }
            Self::Export => export(plugin),
        }
    }
}

/// Sends the plugin's logged spans to its sinks. The grants are read for the
/// checks of their folder, which holds the user's choice of sinks too.
fn export(plugin: Plugin) -> Result<(), ServeError> {
    let name = plugin.name();
    let file = GrantsFile::locate(name, |key| std::env::var_os(key))?;
    file.load()?;
    let log = SpanLog::new(state_dir(name, |key| std::env::var_os(key)));
    Outlet::new(log, plugin.build()?.sinks, file)
        .export()
        .map_err(|error| ServeError::Failed {
            code: "export_failed",
            reason: error.to_string(),
        })
}

/// Why a plugin could not be served.
#[derive(Clone, PartialEq, Eq)]
pub enum ServeError {
    /// The definition is invalid.
    Build(BuildError),
    /// The grants file was refused.
    Grants(GrantError),
    /// The worker could not reply, or a hook could not be answered: named
    /// by `code`.
    Failed { code: &'static str, reason: String },
}

impl From<BuildError> for ServeError {
    fn from(error: BuildError) -> Self {
        Self::Build(error)
    }
}

impl From<GrantError> for ServeError {
    fn from(error: GrantError) -> Self {
        Self::Grants(error)
    }
}

impl fmt::Display for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(error) => error.fmt(f),
            Self::Grants(error) => error.fmt(f),
            Self::Failed { code, reason } => write!(f, "{code} {reason}"),
        }
    }
}

// A plugin's main returns this error, and Rust prints a returned error with
// Debug: show the user the named reason rather than the enum's structure.
impl fmt::Debug for ServeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for ServeError {}

#[cfg(test)]
mod tests {
    use super::{EXPORT_FLAG, HOOK_FLAG, Internal, WORKER_FLAG};

    #[test]
    fn only_tack_s_own_flags_start_a_worker_or_a_hook() {
        let parse = |arg: &str| Internal::parse(Some(std::ffi::OsStr::new(arg)));

        assert_eq!(parse(WORKER_FLAG), Some(Internal::Worker));
        assert_eq!(parse(HOOK_FLAG), Some(Internal::Hook));
        assert_eq!(parse(EXPORT_FLAG), Some(Internal::Export));
        assert_eq!(parse("--mcp"), None);
        assert_eq!(Internal::parse(None), None);
    }

    #[test]
    fn binary_is_the_running_program_by_its_real_path() {
        let found = super::binary().ok();
        let expected = std::env::current_exe().and_then(std::fs::canonicalize).ok();

        assert!(found.as_deref().is_some_and(std::path::Path::is_absolute));
        assert_eq!(found, expected);
    }
}
