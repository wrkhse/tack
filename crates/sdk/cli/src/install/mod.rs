//! `install <harness>` makes the plugin's tools native in a coding agent;
//! `install <harness> --remove` removes exactly what it wrote.
//!
//! `OpenCode` and Pi get a small generated JavaScript plugin that keeps one
//! `<plugin> --mcp` process per session; Claude Code and Codex get a plugin
//! manifest that bundles `<plugin> --mcp` as an MCP server. Every file names
//! the installed binary by its absolute path.

mod codex;
mod files;
#[cfg(test)]
mod tests;
mod trust;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hooks::{event_names, kinds};
use crate::manifest::Manifest;

/// A coding agent the plugin installs into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Schema)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Opencode,
    Claude,
    Codex,
    Pi,
}

impl Harness {
    /// Every harness.
    pub const ALL: [Self; 4] = [Self::Opencode, Self::Claude, Self::Codex, Self::Pi];

    /// The harness as `install` names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Opencode => "opencode",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Pi => "pi",
        }
    }

    /// The harness `name` names, as `as_str` writes it.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|harness| harness.as_str() == name)
    }
}

/// The argument of `install`.
#[derive(Deserialize, Schema)]
struct Target {
    /// opencode, claude, codex or pi.
    harness: Harness,
}

/// The options of `install`.
#[derive(Deserialize, Schema)]
struct Options {
    /// Remove what install wrote instead.
    #[serde(default)]
    remove: bool,
}

/// One file or folder written or removed, or a harness command run.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Row {
    pub action: &'static str,
    pub path: String,
}

impl Row {
    fn new(action: &'static str, path: &Path) -> Self {
        Self {
            action,
            path: path.display().to_string(),
        }
    }
}

/// `install <harness>`, and `install <harness> --remove`.
pub fn command(manifest: Arc<Manifest>) -> Command {
    Command::new()
        .description(
            "Install the tools as a native plugin in opencode, claude, codex or pi; --remove takes it away",
        )
        .mcp(false)
        .run(move |c: Context<Target, Options>| {
            let manifest = Arc::clone(&manifest);
            async move {
                let binary = crate::binary()?;
                let plan = Plan::new(&manifest, &binary, c.args.harness, OsStr::new("codex"));
                if c.options.remove {
                    plan.uninstall().await
                } else {
                    plan.install().await
                }
            }
        })
}

/// What installing into one harness writes, for one binary.
struct Plan<'a> {
    manifest: &'a Manifest,
    binary: &'a Path,
    harness: Harness,
    /// The `codex` program Codex installs run, found on `PATH`.
    codex: &'a OsStr,
}

impl<'a> Plan<'a> {
    const fn new(
        manifest: &'a Manifest,
        binary: &'a Path,
        harness: Harness,
        codex: &'a OsStr,
    ) -> Self {
        Self {
            manifest,
            binary,
            harness,
            codex,
        }
    }

    async fn install(&self) -> Result<Vec<Row>, incur::Error> {
        match self.harness {
            Harness::Opencode | Harness::Pi | Harness::Claude => {
                let (path, text) = self.file()?;
                files::write(&path, &text)
            }
            Harness::Codex => codex::install(self).await,
        }
    }

    async fn uninstall(&self) -> Result<Vec<Row>, incur::Error> {
        match self.harness {
            Harness::Opencode | Harness::Pi | Harness::Claude => {
                let path = self.file_path();
                files::remove(&path, &self.folder())
            }
            Harness::Codex => codex::uninstall(self).await,
        }
    }

    /// The folder that holds everything installed into this harness.
    fn folder(&self) -> PathBuf {
        let homes = &self.manifest.homes;
        let name = self.manifest.name;
        match self.harness {
            Harness::Opencode => homes.config.join("opencode/plugins").join(name),
            Harness::Pi => homes.pi.join("extensions").join(name),
            Harness::Claude => homes.claude.join("skills").join(name),
            Harness::Codex => homes.plugin.join("codex"),
        }
    }

    /// The one file a file-only harness reads.
    fn file_path(&self) -> PathBuf {
        let folder = self.folder();
        match self.harness {
            Harness::Opencode | Harness::Pi => folder.join("index.js"),
            Harness::Claude | Harness::Codex => folder.join(".claude-plugin/plugin.json"),
        }
    }

    /// The one file a file-only harness reads, and its text.
    fn file(&self) -> Result<(PathBuf, String), incur::Error> {
        let text = match self.harness {
            Harness::Opencode => self.script("opencode", OPENCODE)?,
            Harness::Pi => self.script("pi", PI)?,
            Harness::Claude | Harness::Codex => self.claude_manifest()?,
        };

        Ok((self.file_path(), text))
    }

    /// Claude Code's plugin manifest: the bundled server and the command
    /// hooks.
    fn claude_manifest(&self) -> Result<String, incur::Error> {
        let mut manifest = json!({
            "name": self.manifest.name,
            "version": self.version(),
            "description": self.description(),
            "mcpServers": self.servers()?,
        });
        if let (Some(hooks), Some(fields)) = (self.command_hooks()?, manifest.as_object_mut()) {
            fields.insert("hooks".to_owned(), hooks);
        }
        pretty(&manifest)
    }

    /// The installed binary's path as text: every file names it in JSON.
    fn bin(&self) -> Result<&'a str, incur::Error> {
        self.binary.to_str().ok_or_else(|| {
            let shown = self.binary.display();
            incur::Error::new(
                "install_binary_not_utf8",
                format!("install_binary_not_utf8 {shown}: move the binary to a UTF-8 path"),
            )
        })
    }

    /// How long a harness waits for the plugin's slowest tool, in seconds.
    pub(super) fn tool_wait_sec(&self) -> u64 {
        let slowest = self.manifest.tools.iter().map(|tool| tool.limit).max();
        harness_wait(slowest.unwrap_or(tack_plugin::DEFAULT_LIMIT)).as_secs()
    }

    /// The MCP server entry Claude Code and Codex start.
    fn servers(&self) -> Result<Value, incur::Error> {
        Ok(json!({ self.manifest.name: { "command": self.bin()?, "args": ["--mcp"] } }))
    }

    /// The command hooks Claude Code and Codex run, one per hook the plugin
    /// answers, each `<plugin> --tack-hook <harness>`; none when it answers
    /// none.
    pub(super) fn command_hooks(&self) -> Result<Option<Value>, incur::Error> {
        let mut events = serde_json::Map::new();
        for hook in self.command_events()? {
            let groups = events
                .entry(hook.event)
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(groups) = groups {
                groups.push(hook.group());
            }
        }

        Ok((!events.is_empty()).then_some(Value::Object(events)))
    }

    /// One command hook for each hook the plugin answers, in the order
    /// `command_hooks` groups them under their events.
    pub(super) fn command_events(&self) -> Result<Vec<CommandHook>, incur::Error> {
        let bin = quoted(self.bin()?);
        let mut hooks: Vec<CommandHook> = Vec::new();
        for info in &self.manifest.hooks {
            let tools = kinds::tools(self.harness, info.only.as_deref());
            // A hook whose kinds this harness has no tool for never runs here.
            if tools.as_ref().is_some_and(Vec::is_empty) {
                continue;
            }
            for &event in event_names(info.hook) {
                let group = hooks.iter().filter(|hook| hook.event == event).count();
                hooks.push(CommandHook {
                    event,
                    group,
                    command: format!("{bin} --tack-hook {} {}", self.harness.as_str(), info.hook),
                    observe: info.observe,
                    matcher: tools.as_deref().map(matcher),
                    timeout: harness_wait(info.limit).as_secs(),
                });
            }
        }
        Ok(hooks)
    }

    fn version(&self) -> &'static str {
        self.manifest.version.unwrap_or("0.0.0")
    }

    fn description(&self) -> &'static str {
        self.manifest.description.unwrap_or(self.manifest.name)
    }

    /// The JavaScript plugin: the MCP client, then `harness`'s registration,
    /// which lists the tools from the server as it loads.
    fn script(&self, harness: &str, registration: &str) -> Result<String, incur::Error> {
        Ok(format!(
            "// Generated by `{name} install {harness}`. Run it again to update; edits are overwritten.\n\
             const BIN = {bin};\n\
             const PLUGIN = {plugin};\n\
             const DESCRIPTION = {description};\n\
             const HARNESS = {harness_name};\n\
             const HOOKS = {hooks};\n\
             const TOOL_DEADLINES = {deadlines};\n\
             {CLIENT}{HOOK}{registration}",
            name = self.manifest.name,
            bin = json!(self.bin()?),
            plugin = json!(self.manifest.name),
            description = json!(self.description()),
            harness_name = json!(harness),
            hooks = json!(
                self.manifest
                    .hooks
                    .iter()
                    .map(|info| json!({
                        "hook": info.hook,
                        "observe": info.observe,
                        "tools": kinds::tools(self.harness, info.only.as_deref()),
                        "deadline_ms": millis(info.limit),
                    }))
                    .collect::<Vec<_>>()
            ),
            deadlines = Value::Object(
                self.manifest
                    .tools
                    .iter()
                    .map(|tool| (tool.name.to_owned(), json!(millis(tool.limit))))
                    .collect()
            ),
        ))
    }
}

/// How long a harness waits for a call whose worker may run `limit`: a
/// little longer, so the worker's own limit names the failure.
pub const fn harness_wait(limit: Duration) -> Duration {
    limit.saturating_add(Duration::from_secs(15))
}

const CLIENT: &str = include_str!("client.js");
const HOOK: &str = include_str!("hook.js");
const OPENCODE: &str = include_str!("opencode.js");
const PI: &str = include_str!("pi.js");

const fn millis(limit: Duration) -> u128 {
    harness_wait(limit).as_millis()
}

/// One command hook Claude Code or Codex runs: its event, its group's
/// place among that event's groups, and the command.
pub struct CommandHook {
    pub event: &'static str,
    pub group: usize,
    /// The tools that raise it, as the harness's matcher; every tool when
    /// `None`.
    pub matcher: Option<String>,
    pub command: String,
    /// Run in the background: the harness does not wait for it.
    pub observe: bool,
    /// How long the harness waits for it, in seconds.
    pub timeout: u64,
}

impl CommandHook {
    fn group(&self) -> Value {
        let mut group = json!({ "hooks": [self.handler()] });
        if let (Some(matcher), Some(fields)) = (&self.matcher, group.as_object_mut()) {
            fields.insert("matcher".to_owned(), json!(matcher));
        }
        group
    }

    fn handler(&self) -> Value {
        let mut handler = json!({
            "type": "command",
            "command": self.command,
            "timeout": self.timeout,
        });
        if self.observe
            && let Some(fields) = handler.as_object_mut()
        {
            fields.insert("async".to_owned(), Value::Bool(true));
        }
        handler
    }
}

/// A matcher for exactly `tools`: Claude Code and Codex read it as a regex.
fn matcher(tools: &[String]) -> String {
    let names: Vec<String> = tools.iter().map(|tool| regex_escaped(tool)).collect();
    format!("^({})$", names.join("|"))
}

fn regex_escaped(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            let special = "\\.+*?()|[]{}^$#&-~".contains(c);
            special.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// `path` as one POSIX shell word.
fn quoted(path: &str) -> String {
    format!("'{}'", path.replace('\'', r"'\''"))
}

fn pretty(value: &Value) -> Result<String, incur::Error> {
    let mut text = serde_json::to_string_pretty(value).map_err(|error| failed(&error))?;
    text.push('\n');
    Ok(text)
}

fn failed(error: &dyn std::fmt::Display) -> incur::Error {
    incur::Error::new("install_failed", format!("install_failed {error}"))
}
