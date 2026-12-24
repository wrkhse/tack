//! Hooks: events a harness raises, the payload each carries, and the verdict
//! a plugin answers with.

use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Every core hook, by name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HookName {
    /// Before a harness tool runs.
    ToolBefore,
    /// After a harness tool ran.
    ToolAfter,
    /// A user message is about to be sent.
    Prompt,
    /// A user or agent message is complete.
    Message,
    /// A session finished a turn.
    Idle,
    /// The harness asks the user to permit something.
    Ask,
    /// The harness builds the tools an agent sees.
    ToolList,
    /// The harness builds its model catalog.
    Models,
}

impl HookName {
    /// Every core hook.
    pub const ALL: [Self; 8] = [
        Self::ToolBefore,
        Self::ToolAfter,
        Self::Prompt,
        Self::Message,
        Self::Idle,
        Self::Ask,
        Self::ToolList,
        Self::Models,
    ];

    /// The hook's name as tack writes it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ToolBefore => "ToolBefore",
            Self::ToolAfter => "ToolAfter",
            Self::Prompt => "Prompt",
            Self::Message => "Message",
            Self::Idle => "Idle",
            Self::Ask => "Ask",
            Self::ToolList => "ToolList",
            Self::Models => "Models",
        }
    }

    /// Whether the hook gates one tool call. A failing handler of a tool hook
    /// denies the call; a failing handler of an event hook keeps the event.
    #[must_use]
    pub const fn is_tool(self) -> bool {
        matches!(self, Self::ToolBefore | Self::ToolAfter)
    }

    /// The hook named `name`, as `as_str` writes it.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|hook| hook.as_str() == name)
    }
}

impl fmt::Display for HookName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A hook's payload: what the harness's event carries. Each payload type
/// names one hook, so a handler's first parameter chooses the hook it answers.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a hook payload",
    label = "a hook handler's first parameter names its hook",
    note = "use a core hook's payload, such as `ToolBefore`"
)]
pub trait Hook: Serialize + DeserializeOwned + Send + 'static {
    /// The hook this payload belongs to.
    const NAME: HookName;

    /// What a handler of this hook answers.
    type Answer: Into<Verdict> + Send + 'static;
}

/// What a harness tool does, the same in every harness: `.only` names
/// kinds, and each native plugin maps a kind to its harness's own tools.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    /// Reads a file.
    Read,
    /// Creates or overwrites a file.
    Write,
    /// Changes part of a file.
    Edit,
    /// Runs a shell command.
    Shell,
    /// Fetches a URL.
    Fetch,
    /// Searches file contents.
    Search,
    /// The one tool of this exact name, in harnesses that have it, such as
    /// an MCP tool.
    Named(String),
}

impl ToolKind {
    /// Whether a call of `tool` doing `kinds` is of this kind.
    #[must_use]
    pub fn matches(&self, tool: &str, kinds: &[Self]) -> bool {
        match self {
            Self::Named(name) => name == tool,
            kind => kinds.contains(kind),
        }
    }
}

/// A harness tool about to run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolBefore {
    /// The tool's name in the harness, such as `Bash` or `mcp__fs__read`.
    pub tool: String,
    /// What the call does; two kinds for a patch that adds one file and
    /// changes another, none for a tool outside the kinds.
    #[serde(default)]
    pub kinds: Vec<ToolKind>,
    /// The tool's arguments as the harness gives them.
    pub input: Value,
}

impl Hook for ToolBefore {
    const NAME: HookName = HookName::ToolBefore;
    type Answer = Verdict;
}

/// A harness tool that ran, with its result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolAfter {
    /// The tool's name in the harness.
    pub tool: String,
    /// What the call did, as `ToolBefore` gives it.
    #[serde(default)]
    pub kinds: Vec<ToolKind>,
    /// The tool's arguments as the harness gave them.
    pub input: Value,
    /// The tool's result as the harness gives it. A rewrite replaces it in
    /// `OpenCode` and Pi; Claude Code and Codex give the agent the
    /// rewritten result in place of the tool's.
    pub result: Value,
}

impl Hook for ToolAfter {
    const NAME: HookName = HookName::ToolAfter;
    type Answer = Verdict;
}

/// A user message about to be sent. A rewrite sends its text instead; a
/// deny keeps the message from the agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    /// The message as the user wrote it.
    pub text: String,
}

impl Hook for Prompt {
    const NAME: HookName = HookName::Prompt;
    type Answer = Gate;
}

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The person using the harness.
    User,
    /// The agent.
    Assistant,
}

/// A complete user or agent message. Observed: its verdict is ignored.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

impl Hook for Message {
    const NAME: HookName = HookName::Message;
    type Answer = Verdict;
}

/// A session finished a turn and waits for the user. A nudge gives the agent
/// one more turn instead.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Idle {
    /// Whether a nudge already continued the session since the user's last
    /// message. Another one is dropped, so a nudge never loops.
    #[serde(default)]
    pub nudged: bool,
}

impl Hook for Idle {
    const NAME: HookName = HookName::Idle;
    type Answer = Nudge;
}

/// The harness asks the user to permit `tool` with `input`. A deny refuses
/// it without asking; an allow leaves the question to the user.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// The tool, or the action, the harness asks about.
    pub tool: String,
    /// What it would do, as the harness gives it.
    pub input: Value,
}

impl Hook for Ask {
    const NAME: HookName = HookName::Ask;
    type Answer = Verdict;
}

/// One tool the agent sees, as `ToolList` carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolEntry {
    /// The tool's id.
    pub id: String,
    /// The namespace it is listed under, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Whether it is called inside Code Mode; `None` is the harness's
    /// default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codemode: Option<CodeMode>,
    /// Whether it stays listed when Code Mode holds the others; `None` is
    /// the harness's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

/// How a tool sits in Code Mode: out of it or in it, or in it with options
/// the harness reads, such as `OpenCode`'s `pinned` and `idempotent`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CodeMode {
    /// `false`: called directly; `true`: inside Code Mode.
    Inside(bool),
    /// Inside Code Mode, with these options.
    With(serde_json::Map<String, Value>),
}

/// The harness builds the tools an agent sees. A rewrite is the list the
/// agent gets: a tool left out is removed, and a changed entry is updated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolList {
    /// Every tool, in the harness's order.
    pub tools: Vec<ToolEntry>,
}

impl Hook for ToolList {
    const NAME: HookName = HookName::ToolList;
    type Answer = Change<Self>;
}

/// A model's token limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    /// The context window.
    pub context: u64,
    /// The most input tokens, when the provider caps input apart from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    /// The most output tokens.
    pub output: u64,
}

/// One model of the catalog, as `Models` carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    /// The provider's id.
    pub provider: String,
    /// The model's id within its provider.
    pub id: String,
    /// The limits the harness uses.
    pub limit: Limit,
    /// The limits the provider's own catalog gives, before any change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Limit>,
}

/// The harness builds its model catalog. A rewrite is the catalog: a model
/// left out is removed, and a changed limit is updated.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Models {
    /// Every model, in the harness's order.
    pub models: Vec<ModelEntry>,
}

impl Hook for Models {
    const NAME: HookName = HookName::Models;
    type Answer = Change<Self>;
}

/// The answer of a hook that builds a list: keep it, or make it this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change<H> {
    /// The list stays as the harness built it.
    Keep,
    /// The list becomes this.
    To(H),
}

impl<H: Hook> From<Change<H>> for Verdict {
    fn from(change: Change<H>) -> Self {
        match change {
            Change::Keep => Self::Allow,
            Change::To(payload) => match serde_json::to_value(payload) {
                Ok(payload) => Self::Rewrite {
                    hook: H::NAME,
                    payload,
                },
                Err(error) => Self::deny(format!("rewrite_failed {error}")),
            },
        }
    }
}

/// A plugin's answer to a hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
pub enum Verdict {
    /// The event goes on unchanged.
    Allow,
    /// The event is refused, and the agent is told why.
    Deny {
        /// Why, as the agent reads it.
        reason: String,
    },
    /// The event goes on with `payload` in place of the harness's own.
    Rewrite {
        /// The hook whose payload this replaces.
        hook: HookName,
        /// The replacement payload.
        payload: Value,
    },
    /// The event goes on with these fields added. `Idle` reads `text`, which
    /// the agent gets as its next turn.
    Annotate {
        /// What is added, by name.
        fields: serde_json::Map<String, Value>,
    },
}

impl Verdict {
    /// The event goes on unchanged.
    #[must_use]
    pub const fn allow() -> Self {
        Self::Allow
    }

    /// The event is refused for `reason`.
    #[must_use]
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
        }
    }

    /// The event goes on with `payload` in place of the harness's own.
    #[must_use]
    pub fn rewrite<H: Hook<Answer = Self>>(payload: H) -> Self {
        match serde_json::to_value(payload) {
            Ok(payload) => Self::Rewrite {
                hook: H::NAME,
                payload,
            },
            Err(error) => Self::deny(format!("rewrite_failed {error}")),
        }
    }

    /// The replacement payload for `H`, when this verdict rewrites `H`.
    ///
    /// # Errors
    ///
    /// A message naming the mismatch when the verdict rewrites another hook,
    /// or its payload does not fit `H`.
    pub fn rewritten<H: Hook<Answer = Self>>(&self) -> Result<Option<H>, String> {
        let Self::Rewrite { hook, payload } = self else {
            return Ok(None);
        };
        if *hook != H::NAME {
            return Err(format!("rewrite_mismatch {hook} answered {}", H::NAME));
        }

        serde_json::from_value(payload.clone())
            .map(Some)
            .map_err(|error| format!("rewrite_invalid {error}"))
    }
}

/// `Prompt`'s answer: the prompt goes through or is kept back. A prompt is
/// never rewritten, so a harness's prompt cache holds:
///
/// ```compile_fail,E0271
/// use tack_core::{Prompt, Verdict};
///
/// let _ = Verdict::rewrite(Prompt { text: "other".to_owned() });
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The prompt goes through.
    Allow,
    /// The prompt is kept back, and the user is told why.
    Deny {
        /// Why, as the user reads it.
        reason: String,
    },
}

impl Gate {
    /// The prompt goes through.
    #[must_use]
    pub const fn allow() -> Self {
        Self::Allow
    }

    /// The prompt is kept back for `reason`.
    #[must_use]
    pub fn deny(reason: impl Into<String>) -> Self {
        Self::Deny {
            reason: reason.into(),
        }
    }
}

impl From<Gate> for Verdict {
    fn from(gate: Gate) -> Self {
        match gate {
            Gate::Allow => Self::Allow,
            Gate::Deny { reason } => Self::Deny { reason },
        }
    }
}

/// `Idle`'s answer: the session rests, or the agent is told something and
/// takes one more turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nudge {
    /// The session waits for the user.
    Allow,
    /// The agent goes on, told this.
    Say {
        /// What the agent reads.
        text: String,
    },
}

impl Nudge {
    /// The session waits for the user.
    #[must_use]
    pub const fn allow() -> Self {
        Self::Allow
    }

    /// The agent reads `text` and takes one more turn, at most once per user
    /// message.
    #[must_use]
    pub fn say(text: impl Into<String>) -> Self {
        Self::Say { text: text.into() }
    }
}

impl From<Nudge> for Verdict {
    fn from(nudge: Nudge) -> Self {
        match nudge {
            Nudge::Allow => Self::Allow,
            Nudge::Say { text } => Self::Annotate {
                fields: serde_json::Map::from_iter([("text".to_owned(), Value::String(text))]),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn round_trip(verdict: &Verdict) -> Option<Verdict> {
        serde_json::to_string(verdict)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
    }

    fn call() -> ToolBefore {
        ToolBefore {
            tool: "Bash".to_owned(),
            kinds: vec![ToolKind::Shell],
            input: json!({ "command": "ls" }),
        }
    }

    #[test]
    fn a_gate_is_an_allow_or_a_deny() {
        assert_eq!(Verdict::from(Gate::allow()), Verdict::allow());
        assert_eq!(Verdict::from(Gate::deny("no")), Verdict::deny("no"));
    }

    #[test]
    fn a_nudge_is_an_allow_or_an_annotate_with_its_text() {
        assert_eq!(Verdict::from(Nudge::allow()), Verdict::allow());
        assert_eq!(
            serde_json::to_value(Verdict::from(Nudge::say("go on"))).ok(),
            Some(json!({ "verdict": "annotate", "fields": { "text": "go on" } }))
        );
    }

    #[test]
    fn each_verdict_round_trips_through_json() {
        let verdicts = [
            Verdict::allow(),
            Verdict::deny("no"),
            Verdict::rewrite(call()),
            Verdict::from(Nudge::say("go on")),
        ];

        for verdict in verdicts {
            assert_eq!(round_trip(&verdict).as_ref(), Some(&verdict));
        }
    }

    #[test]
    fn verdicts_are_written_by_name() {
        let written = [
            serde_json::to_value(Verdict::allow()).ok(),
            serde_json::to_value(Verdict::deny("no")).ok(),
            serde_json::to_value(Verdict::rewrite(call())).ok(),
        ];

        assert_eq!(
            written,
            [
                Some(json!({ "verdict": "allow" })),
                Some(json!({ "verdict": "deny", "reason": "no" })),
                Some(json!({
                    "verdict": "rewrite",
                    "hook": "ToolBefore",
                    "payload": {
                        "tool": "Bash",
                        "kinds": ["shell"],
                        "input": { "command": "ls" },
                    },
                })),
            ]
        );
    }

    #[test]
    fn rewritten_gives_the_payload_of_its_own_hook_only() {
        let rewrite = Verdict::rewrite(call());
        let foreign = Verdict::Rewrite {
            hook: HookName::ToolBefore,
            payload: json!({ "tool": 1 }),
        };

        assert_eq!(rewrite.rewritten::<ToolBefore>(), Ok(Some(call())));
        assert_eq!(Verdict::allow().rewritten::<ToolBefore>(), Ok(None));
        assert!(foreign.rewritten::<ToolBefore>().is_err());
    }

    #[test]
    fn kinds_are_written_by_name_and_a_named_tool_carries_its_name() {
        let kinds = [ToolKind::Write, ToolKind::Named("mcp__fs__read".to_owned())];

        let written = serde_json::to_value(&kinds).ok();

        assert_eq!(
            written,
            Some(json!(["write", { "named": "mcp__fs__read" }]))
        );
        assert_eq!(
            written.and_then(|value| serde_json::from_value::<Vec<ToolKind>>(value).ok()),
            Some(kinds.to_vec())
        );
    }

    #[test]
    fn a_kind_matches_by_the_call_s_kinds_and_a_named_one_by_its_tool() {
        let kinds = [ToolKind::Write];

        assert!(ToolKind::Write.matches("patch", &kinds));
        assert!(!ToolKind::Edit.matches("patch", &kinds));
        assert!(ToolKind::Named("patch".to_owned()).matches("patch", &[]));
        assert!(!ToolKind::Named("write".to_owned()).matches("patch", &kinds));
    }

    #[test]
    fn hook_names_parse_as_they_are_written() {
        for hook in HookName::ALL {
            assert_eq!(HookName::parse(hook.as_str()), Some(hook));
            assert_eq!(hook.to_string(), hook.as_str());
        }
        assert_eq!(HookName::parse("toolbefore"), None);
        assert!(HookName::ToolBefore.is_tool());
        assert!(HookName::ToolAfter.is_tool());
    }
}
