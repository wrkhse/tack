//! What `skills` and `install` describe: the plugin and its tools, read
//! once from the definition.

use std::ffi::OsString;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use tack_plugin::{HookHandler, HookName, Tool};
use tack_plugin_grants::GrantsFile;

/// The plugin as agents see it.
#[derive(Clone, Debug)]
pub struct Manifest {
    pub name: &'static str,
    pub version: Option<&'static str>,
    pub description: Option<&'static str>,
    /// Every declared tool, granted or not.
    pub tools: Vec<ToolInfo>,
    /// The hooks the plugin answers.
    pub hooks: Vec<HookInfo>,
    pub homes: Homes,
}

impl Manifest {
    /// The tools the grants meet: the ones a skill or native plugin offers.
    pub fn granted(&self) -> impl Iterator<Item = &ToolInfo> {
        self.tools.iter().filter(|tool| tool.granted)
    }
}

/// One tool, as MCP `tools/list` describes it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    /// The tool's name over MCP and in native plugins.
    pub name: &'static str,
    /// Its command-line name.
    #[serde(skip)]
    pub command: String,
    pub description: &'static str,
    pub input_schema: Value,
    #[serde(skip)]
    pub granted: bool,
}

impl ToolInfo {
    pub fn new(tool: &Tool, granted: bool) -> Self {
        Self {
            name: tool.name(),
            command: tool.command_name(),
            description: tool.description().unwrap_or_default(),
            input_schema: tool.input_schema(),
            granted,
        }
    }
}

/// One hook the plugin answers, as a native plugin carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookInfo {
    pub hook: HookName,
    /// The harness does not wait for it.
    pub observe: bool,
}

impl HookInfo {
    /// One entry per hook `handlers` answer, in first-declared order. A hook
    /// is observed only when every handler of it is.
    pub fn of(handlers: &[HookHandler]) -> Vec<Self> {
        let mut hooks: Vec<Self> = Vec::new();
        for handler in handlers {
            match hooks.iter_mut().find(|info| info.hook == handler.hook()) {
                Some(info) => info.observe &= handler.observed(),
                None => hooks.push(Self {
                    hook: handler.hook(),
                    observe: handler.observed(),
                }),
            }
        }
        hooks
    }
}

/// The folders skills and native plugins are written to, from the
/// environment each harness reads. A relative override is ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Homes {
    /// `$HOME`: `~/.agents/skills` is read by Codex, `OpenCode` and Pi.
    pub home: PathBuf,
    /// `$XDG_CONFIG_HOME` or `~/.config`: `OpenCode`'s `opencode/plugins`.
    pub config: PathBuf,
    /// `$CLAUDE_CONFIG_DIR` or `~/.claude`.
    pub claude: PathBuf,
    /// `$PI_CODING_AGENT_DIR` or `~/.pi/agent`.
    pub pi: PathBuf,
    /// `$CODEX_HOME` or `~/.codex`: its `config.toml` holds hook trust.
    pub codex: PathBuf,
    /// The plugin's config folder, beside `grants.toml`: it holds the Codex
    /// marketplace.
    pub plugin: PathBuf,
}

impl Homes {
    pub fn locate(file: &GrantsFile, env: impl Fn(&str) -> Option<OsString>) -> Self {
        let home = file.home().to_path_buf();
        let absolute = |key| {
            env(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };

        Self {
            config: file.config().to_path_buf(),
            claude: absolute("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude")),
            pi: absolute("PI_CODING_AGENT_DIR").unwrap_or_else(|| home.join(".pi/agent")),
            codex: absolute("CODEX_HOME").unwrap_or_else(|| home.join(".codex")),
            plugin: file.folder().to_path_buf(),
            home,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homes_follow_each_harness_override_when_absolute() {
        let env = |key: &str| match key {
            "HOME" => Some("/h".into()),
            "XDG_CONFIG_HOME" => Some("/x".into()),
            "CLAUDE_CONFIG_DIR" => Some("/c".into()),
            "PI_CODING_AGENT_DIR" => Some("relative".into()),
            _ => None,
        };
        let file = GrantsFile::locate("p", env).expect("a home");
        let bare =
            GrantsFile::locate("p", |key| (key == "HOME").then(|| "/h".into())).expect("a home");

        let homes = Homes::locate(&file, env);
        let plain = Homes::locate(&bare, |_| None);

        assert_eq!(homes.config, PathBuf::from("/x"));
        assert_eq!(homes.plugin, PathBuf::from("/x/p"));
        assert_eq!(homes.claude, PathBuf::from("/c"));
        assert_eq!(homes.pi, PathBuf::from("/h/.pi/agent"));
        assert_eq!(homes.codex, PathBuf::from("/h/.codex"));
        assert_eq!(plain.config, PathBuf::from("/h/.config"));
        assert_eq!(plain.claude, PathBuf::from("/h/.claude"));
        assert_eq!(plain.plugin, PathBuf::from("/h/.config/p"));
    }

    async fn gate(
        _: tack_core::ToolBefore,
        _: tack_plugin::Cx,
    ) -> Result<tack_core::Verdict, tack_core::Deny> {
        Ok(tack_core::Verdict::allow())
    }

    async fn ran(
        _: tack_core::ToolAfter,
        _: tack_plugin::Cx,
    ) -> Result<tack_core::Verdict, tack_core::Deny> {
        Ok(tack_core::Verdict::allow())
    }

    #[test]
    fn each_hook_is_listed_once_and_observed_only_when_every_handler_is() {
        use tack_plugin::hook;

        let hooks = HookInfo::of(&[hook!(gate).observe(), hook!(ran).observe(), hook!(gate)]);

        assert_eq!(
            hooks,
            [
                HookInfo {
                    hook: HookName::ToolBefore,
                    observe: false
                },
                HookInfo {
                    hook: HookName::ToolAfter,
                    observe: true
                },
            ]
        );
    }

    #[test]
    fn granted_offers_only_the_tools_the_grants_meet() {
        let scratch = crate::testing::Scratch::new("granted");
        let manifest = scratch.manifest(None, None);

        let names: Vec<_> = manifest.granted().map(|tool| tool.name).collect();

        assert_eq!(names, ["read_file"]);
    }
}
