//! Which harness tools are of which `ToolKind`, per the architecture plan's
//! table. A patch tool's kinds come from the patch: an added file is a
//! write, a changed one an edit.

use serde_json::Value;
use tack_core::ToolKind;

use crate::install::Harness;

/// Every kind but `Named`, in the table's order.
const KINDS: [ToolKind; 6] = [
    ToolKind::Read,
    ToolKind::Write,
    ToolKind::Edit,
    ToolKind::Shell,
    ToolKind::Fetch,
    ToolKind::Search,
];

/// `harness`'s tools of `kind`; none when the harness has no such tool.
pub fn names(harness: Harness, kind: &ToolKind) -> Vec<String> {
    let names: &[&str] = match (harness, kind) {
        (_, ToolKind::Named(name)) => return vec![name.clone()],
        (Harness::Opencode, ToolKind::Write) => &["write", "patch"],
        (Harness::Opencode, ToolKind::Edit) => &["edit", "patch"],
        (Harness::Opencode, ToolKind::Shell) => &["shell"],
        (Harness::Opencode, ToolKind::Fetch) => &["webfetch"],
        (Harness::Opencode | Harness::Pi, ToolKind::Search) => &["grep"],
        (Harness::Claude, ToolKind::Read) => &["Read"],
        (Harness::Claude, ToolKind::Write) => &["Write"],
        (Harness::Claude, ToolKind::Edit) => &["Edit"],
        (Harness::Claude | Harness::Codex, ToolKind::Shell) => &["Bash"],
        (Harness::Claude, ToolKind::Fetch) => &["WebFetch"],
        (Harness::Claude, ToolKind::Search) => &["Grep", "Glob"],
        (Harness::Codex, ToolKind::Write | ToolKind::Edit) => &["apply_patch"],
        (Harness::Opencode | Harness::Pi, ToolKind::Read) => &["read"],
        (Harness::Pi, ToolKind::Write) => &["write"],
        (Harness::Pi, ToolKind::Edit) => &["edit"],
        (Harness::Pi, ToolKind::Shell) => &["bash"],
        (Harness::Codex, ToolKind::Read | ToolKind::Fetch | ToolKind::Search)
        | (Harness::Pi, ToolKind::Fetch) => &[],
    };
    names.iter().map(|&name| name.to_owned()).collect()
}

/// `harness`'s tools of any of `kinds`, each once, or `None` for every
/// tool when `kinds` is `None`.
pub fn tools(harness: Harness, kinds: Option<&[ToolKind]>) -> Option<Vec<String>> {
    let mut tools: Vec<String> = Vec::new();
    for kind in kinds? {
        for name in names(harness, kind) {
            if !tools.contains(&name) {
                tools.push(name);
            }
        }
    }
    Some(tools)
}

/// What a call of `tool` with `input` does in `harness`.
pub fn of(harness: Harness, tool: &str, input: &Value) -> Vec<ToolKind> {
    let kinds: Vec<ToolKind> = KINDS
        .into_iter()
        .filter(|kind| names(harness, kind).iter().any(|name| name == tool))
        .collect();
    if !(kinds.contains(&ToolKind::Write) && kinds.contains(&ToolKind::Edit)) {
        return kinds;
    }
    let (mut adds, mut updates) = (false, false);
    lines(input, &mut |line| {
        adds |= line.starts_with("*** Add File:");
        updates |= line.starts_with("*** Update File:");
    });
    match (adds, updates) {
        (true, false) => vec![ToolKind::Write],
        (false, true) => vec![ToolKind::Edit],
        _ => kinds,
    }
}

fn lines(value: &Value, each: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => text.lines().for_each(|line| each(line.trim_start())),
        Value::Array(items) => items.iter().for_each(|item| lines(item, each)),
        Value::Object(fields) => fields.values().for_each(|item| lines(item, each)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tack_core::ToolKind::{Edit, Fetch, Named, Read, Search, Shell, Write};

    use super::*;

    #[test]
    fn every_cell_of_the_table_names_its_tools() {
        let cell = |harness, kind| names(harness, &kind).join(",");
        let rows = [
            (Read, ["read", "Read", "", "read"]),
            (Write, ["write,patch", "Write", "apply_patch", "write"]),
            (Edit, ["edit,patch", "Edit", "apply_patch", "edit"]),
            (Shell, ["shell", "Bash", "Bash", "bash"]),
            (Fetch, ["webfetch", "WebFetch", "", ""]),
            (Search, ["grep", "Grep,Glob", "", "grep"]),
        ];

        for (kind, expected) in rows {
            let got = [
                Harness::Opencode,
                Harness::Claude,
                Harness::Codex,
                Harness::Pi,
            ]
            .map(|harness| cell(harness, kind.clone()));
            assert_eq!(got, expected, "{kind:?}");
        }
        assert_eq!(cell(Harness::Pi, Named("mcp__x".to_owned())), "mcp__x");
    }

    #[test]
    fn a_patch_is_a_write_an_edit_or_both_by_what_it_does() {
        let patch =
            |text: &str| json!({ "input": format!("*** Begin Patch\n{text}\n*** End Patch") });

        assert_eq!(
            of(Harness::Codex, "apply_patch", &patch("*** Add File: a")),
            [Write]
        );
        assert_eq!(
            of(Harness::Opencode, "patch", &patch("*** Update File: a")),
            [Edit]
        );
        assert_eq!(
            of(
                Harness::Codex,
                "apply_patch",
                &patch("*** Add File: a\n*** Update File: b")
            ),
            [Write, Edit]
        );
        assert_eq!(of(Harness::Claude, "Write", &json!({})), [Write]);
        assert_eq!(of(Harness::Pi, "mcp_x", &json!({})), []);
    }

    #[test]
    fn only_lists_the_harness_tools_and_none_means_every_tool() {
        assert_eq!(tools(Harness::Opencode, None), None);
        assert_eq!(
            tools(Harness::Opencode, Some(&[Write, Edit])),
            Some(vec![
                "write".to_owned(),
                "patch".to_owned(),
                "edit".to_owned()
            ])
        );
        assert_eq!(tools(Harness::Codex, Some(&[Read])), Some(Vec::new()));
    }

    #[test]
    fn only_a_tool_that_both_writes_and_edits_is_split_by_its_patch() {
        let update = json!({ "content": "*** Update File: a" });
        let listed = json!({ "command": ["apply_patch", "*** Begin Patch\n*** Add File: a\n*** End Patch"] });

        assert_eq!(of(Harness::Claude, "Write", &update), [Write]);
        assert_eq!(of(Harness::Codex, "apply_patch", &listed), [Write]);
    }
}
