//! The harness's tool call an MCP request came from, read from the ids each
//! harness puts in the request's `_meta`.

use serde::Deserialize;
use serde_json::{Map, Value};
use tack_plugin::Meta;

use crate::hooks::Call;
use crate::install::Harness;

/// The key the generated scripts for `OpenCode` and Pi send the call under.
const TACK: &str = "tack/call";

/// Claude Code's key for the call's id. Its session is in the environment.
const CLAUDE: &str = "claudecode/toolUseId";

/// A key only Codex sends, beside its `sessionId` and `callId`.
const CODEX: &str = "x-codex-turn-metadata";

/// The variable Claude Code names its session in, for the servers it starts.
const CLAUDE_SESSION: &str = "CLAUDE_CODE_SESSION_ID";

/// A harness's tool call.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Origin {
    pub harness: Harness,
    #[serde(flatten)]
    pub call: Call,
}

impl Origin {
    /// The call the request with `meta` came from, in the harness that started
    /// this process.
    pub fn running(meta: Meta) -> Option<Self> {
        let meta = meta?;
        Self::of(&meta, std::env::var(CLAUDE_SESSION).ok())
    }

    /// The call `meta` names; `claude_session` is Claude Code's session.
    fn of(meta: &Map<String, Value>, claude_session: Option<String>) -> Option<Self> {
        if let Some(call) = meta.get(TACK) {
            return Self::deserialize(call).ok();
        }
        let text = |key: &str| meta.get(key).and_then(Value::as_str).map(str::to_owned);
        if let Some(id) = text(CLAUDE) {
            let session = claude_session?;
            return Some(Self {
                harness: Harness::Claude,
                call: Call { session, id },
            });
        }
        if !meta.contains_key(CODEX) {
            return None;
        }

        Some(Self {
            harness: Harness::Codex,
            call: Call {
                session: text("sessionId")?,
                id: text("callId")?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::Origin;
    use crate::hooks::Call;
    use crate::install::Harness;

    fn of(meta: &Value, claude_session: Option<&str>) -> Option<Origin> {
        Origin::of(meta.as_object()?, claude_session.map(str::to_owned))
    }

    fn origin(harness: Harness) -> Origin {
        Origin {
            harness,
            call: Call {
                session: "s1".to_owned(),
                id: "c1".to_owned(),
            },
        }
    }

    #[test]
    fn each_harness_s_ids_name_its_call() {
        let tack =
            |harness| json!({"tack/call": {"harness": harness, "session": "s1", "id": "c1"}});
        let claude = json!({"claudecode/toolUseId": "c1", "progressToken": 1});
        let codex = json!({"sessionId": "s1", "callId": "c1", "x-codex-turn-metadata": {}});

        assert_eq!(of(&tack("opencode"), None), Some(origin(Harness::Opencode)));
        assert_eq!(of(&tack("pi"), Some("other")), Some(origin(Harness::Pi)));
        assert_eq!(of(&claude, Some("s1")), Some(origin(Harness::Claude)));
        assert_eq!(of(&codex, None), Some(origin(Harness::Codex)));
    }

    #[test]
    fn a_call_without_both_ids_has_no_origin() {
        for meta in [
            json!({}),
            json!({"progressToken": 1}),
            json!({"tack/call": "c1"}),
            json!({"tack/call": {"harness": "pi", "id": "c1"}}),
            json!({"tack/call": {"harness": "other", "session": "s1", "id": "c1"}}),
            json!({"claudecode/toolUseId": "c1"}),
            json!({"callId": "c1", "x-codex-turn-metadata": {}}),
            json!({"sessionId": "s1", "callId": 1, "x-codex-turn-metadata": {}}),
            json!({"sessionId": "s1", "callId": "c1"}),
        ] {
            assert_eq!(of(&meta, None), None, "{meta}");
        }
    }
}
