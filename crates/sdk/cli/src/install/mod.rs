//! `install <harness>` makes the plugin's tools native in a coding agent;
//! `uninstall <harness>` removes exactly what it wrote.
//!
//! `OpenCode` and Pi get a small generated JavaScript plugin that keeps one
//! `<plugin> --mcp` process per session; Claude Code and Codex get a plugin
//! manifest that bundles `<plugin> --mcp` as an MCP server. Every file names
//! the installed binary by its absolute path.

mod codex;
mod files;
#[cfg(test)]
mod tests;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

/// The arguments of `install` and `uninstall`.
#[derive(Deserialize, Schema)]
struct Target {
    /// opencode, claude, codex or pi.
    harness: Harness,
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

/// `install`, or `uninstall` when `remove` is set.
pub fn command(manifest: Arc<Manifest>, remove: bool) -> Command {
    let description = if remove {
        "Remove the native plugin from opencode, claude, codex or pi"
    } else {
        "Install the granted tools as a native plugin in opencode, claude, codex or pi"
    };

    Command::new()
        .description(description)
        .mcp(false)
        .run(move |c: Context<Target, ()>| {
            let manifest = Arc::clone(&manifest);
            async move {
                let binary = crate::binary()?;
                let plan = Plan::new(&manifest, &binary, c.args.harness, OsStr::new("codex"));
                if remove {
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
            Harness::Opencode => self.script(OPENCODE)?,
            Harness::Pi => self.script(PI)?,
            Harness::Claude | Harness::Codex => pretty(&json!({
                "name": self.manifest.name,
                "version": self.version(),
                "description": self.description(),
                "mcpServers": self.servers()?,
            }))?,
        };

        Ok((self.file_path(), text))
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

    /// The MCP server entry Claude Code and Codex start.
    fn servers(&self) -> Result<Value, incur::Error> {
        Ok(json!({ self.manifest.name: { "command": self.bin()?, "args": ["--mcp"] } }))
    }

    fn version(&self) -> &'static str {
        self.manifest.version.unwrap_or("0.0.0")
    }

    fn description(&self) -> &'static str {
        self.manifest.description.unwrap_or(self.manifest.name)
    }

    /// The JavaScript plugin: the MCP client, then the harness's registration.
    fn script(&self, registration: &str) -> Result<String, incur::Error> {
        let tools: Vec<_> = self.manifest.granted().collect();
        let harness = match self.harness {
            Harness::Opencode => "opencode",
            Harness::Pi => "pi",
            Harness::Claude => "claude",
            Harness::Codex => "codex",
        };

        Ok(format!(
            "// Generated by `{name} install {harness}`. Run it again to update; edits are overwritten.\n\
             const BIN = {bin};\n\
             const PLUGIN = {plugin};\n\
             const DESCRIPTION = {description};\n\
             const TOOLS = {tools};\n\
             {CLIENT}{registration}",
            name = self.manifest.name,
            bin = json!(self.bin()?),
            plugin = json!(self.manifest.name),
            description = json!(self.description()),
            tools = json!(tools),
        ))
    }
}

const CLIENT: &str = include_str!("client.js");
const OPENCODE: &str = include_str!("opencode.js");
const PI: &str = include_str!("pi.js");

fn pretty(value: &Value) -> Result<String, incur::Error> {
    let mut text = serde_json::to_string_pretty(value).map_err(|error| failed(&error))?;
    text.push('\n');
    Ok(text)
}

fn failed(error: &dyn std::fmt::Display) -> incur::Error {
    incur::Error::new("install_failed", format!("install_failed {error}"))
}
