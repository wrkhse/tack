//! Codex runs a plugin's bundled hook only once its exact definition is
//! trusted: `[hooks.state."<key>"]` in `$CODEX_HOME/config.toml` holding the
//! hook's hash. `install codex` is the user's consent, so it writes that
//! trust for each hook it bundles, and `--remove` takes it away.
//!
//! Codex (0.175, `codex-rs/hooks/src/engine/discovery.rs`) keys a plugin hook
//! `<plugin id>:hooks/hooks.json:<event>:<group>:<handler>` and hashes the
//! normalized handler: the event label and the handler with `async`
//! explicit, objects sorted, compact JSON, SHA-256 hex after `sha256:`.

use std::fmt::Write as _;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::CommandHook;

/// One bundled command hook as Codex trusts it.
pub struct Trust {
    /// The state key, without quotes.
    pub key: String,
    /// The hash `trusted_hash` must equal.
    pub hash: String,
}

impl Trust {
    /// The trust for `hook`, the only handler of its group, in the hooks
    /// file of plugin `id`.
    pub fn new(id: &str, hook: &CommandHook, timeout: u64) -> Self {
        let event = label(hook.event);
        Self {
            key: format!("{id}:hooks/hooks.json:{event}:{}:0", hook.group),
            hash: fingerprint({
                let mut group = json!({
                    "event_name": event,
                    "hooks": [{
                        "type": "command",
                        "command": hook.command,
                        "timeout": timeout,
                        "async": hook.observe,
                    }],
                });
                if let (Some(matcher), Some(fields)) = (&hook.matcher, group.as_object_mut()) {
                    fields.insert("matcher".to_owned(), json!(matcher));
                }
                group
            }),
        }
    }

    fn header(&self) -> String {
        format!("[hooks.state.{}]", Value::from(self.key.as_str()))
    }
}

/// `config` with `trusts` written in: each table replaced where it is,
/// or added at the end.
pub fn add(config: &str, trusts: &[Trust]) -> String {
    let mut text = remove(config, trusts);
    for trust in trusts {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let _ = write!(
            text,
            "\n{}\ntrusted_hash = {}\n",
            trust.header(),
            Value::from(trust.hash.as_str())
        );
    }
    text
}

/// `config` without the tables of `trusts`; every other line stays.
pub fn remove(config: &str, trusts: &[Trust]) -> String {
    let headers: Vec<String> = trusts.iter().map(Trust::header).collect();
    let mut kept = String::new();
    let mut skipping = false;
    for line in config.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            skipping = headers.iter().any(|header| header == trimmed);
            // add() puts a blank line before each table; it goes with it.
            if skipping && kept.ends_with("\n\n") {
                kept.pop();
            }
        }
        if !skipping || trimmed.is_empty() {
            kept.push_str(line);
        }
    }
    kept
}

/// Codex's event label: `PreToolUse` is `pre_tool_use`.
fn label(event: &str) -> String {
    let mut label = String::new();
    for (at, c) in event.chars().enumerate() {
        if c.is_ascii_uppercase() && at > 0 {
            label.push('_');
        }
        label.push(c.to_ascii_lowercase());
    }
    label
}

/// Codex's `version_for_toml` over a JSON value.
fn fingerprint(mut value: Value) -> String {
    sort(&mut value);
    let bytes = serde_json::to_vec(&value).unwrap_or_default();
    let mut hash = String::from("sha256:");
    for byte in Sha256::digest(&bytes) {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

fn sort(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let mut sorted: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, mut item) in sorted {
                sort(&mut item);
                map.insert(key, item);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(sort),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_one_codex_wrote_when_trusting_by_hand() {
        // Codex 0.175's /hooks "trust all" wrote this hash for this command.
        let hook = CommandHook {
            event: "PreToolUse",
            group: 0,
            command: "'/Users/stevenjohn/.local/share/opencode/worktree/tack/s2/dist/note-check' --tack-hook codex".to_owned(),
            observe: false,
            timeout: 75,
            matcher: None,
        };

        let trust = Trust::new("note-check@tack-note-check", &hook, 75);

        assert_eq!(
            trust.key,
            "note-check@tack-note-check:hooks/hooks.json:pre_tool_use:0:0"
        );
        assert_eq!(
            trust.hash,
            "sha256:07f57c47165f003ef14815fd50c6dbddee21f052a23ad12562126976cc4ba8ec"
        );
    }

    #[test]
    fn add_replaces_its_own_table_and_keeps_every_other_line() {
        let trust = Trust::new(
            "p@m",
            &CommandHook {
                event: "PreToolUse",
                group: 0,
                command: "x".to_owned(),
                observe: false,
                timeout: 75,
                matcher: None,
            },
            1,
        );
        let config = "model = \"a\"\n\n[hooks.state.\"p@m:hooks/hooks.json:pre_tool_use:0:0\"]\ntrusted_hash = \"old\"\n\n[tui]\nx = 1";

        let added = add(config, std::slice::from_ref(&trust));
        let removed = remove(&added, &[trust]);

        assert_eq!(added.matches("trusted_hash").count(), 1);
        assert!(added.contains("[tui]\nx = 1\n"));
        assert!(!added.contains("old"));
        assert_eq!(removed, "model = \"a\"\n\n[tui]\nx = 1\n");
    }

    #[test]
    fn add_starts_a_new_line_only_after_unfinished_text() {
        let trust = Trust::new(
            "p@m",
            &CommandHook {
                event: "PreToolUse",
                group: 0,
                command: "x".to_owned(),
                observe: false,
                timeout: 75,
                matcher: None,
            },
            1,
        );
        let table = format!(
            "\n{}\ntrusted_hash = {}\n",
            trust.header(),
            Value::from(trust.hash.as_str())
        );
        let trusts = std::slice::from_ref(&trust);

        assert_eq!(add("", trusts), table);
        assert_eq!(add("a = 1", trusts), format!("a = 1\n{table}"));
        assert_eq!(add("a = 1\n", trusts), format!("a = 1\n{table}"));
    }
}
