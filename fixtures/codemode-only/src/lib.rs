//! Keeps interactive questions and `todowrite` on `OpenCode`'s native tool
//! list and moves every other tool into Code Mode, without changing its
//! namespace or permission. The todo sidebar reads direct `todowrite` calls
//! only. `OpenCode` asks again on every registry reload.

use tack::sandbox::sandbox;
use tack::{Change, CodeMode, Cx, Deny, Plugin, ToolList, hook, plugin};

/// The tools that stay direct.
pub const DIRECT_TOOLS: [&str; 2] = ["question", "todowrite"];

const DIRECT: CodeMode = CodeMode::Inside(false);

/// The codemode-only plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("codemode-only")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Moves every tool but question and todowrite into Code Mode")
        .hooks([hook!(move_direct_tools_to_code_mode)])
        .register(sandbox())
}

/// Makes `DIRECT_TOOLS` direct and unpinned, and moves each other direct
/// tool into Code Mode. A tool already in Code Mode, or left to the
/// harness's default, stays as it is.
///
/// # Errors
///
/// Never.
pub async fn move_direct_tools_to_code_mode(
    mut list: ToolList,
    _cx: Cx,
) -> Result<Change<ToolList>, Deny> {
    let before = list.clone();
    for tool in &mut list.tools {
        let direct = tool.codemode == Some(DIRECT);
        if DIRECT_TOOLS.contains(&tool.id.as_str()) {
            if !direct {
                tool.pinned = None;
                tool.codemode = Some(DIRECT);
            }
        } else if direct {
            tool.codemode = Some(CodeMode::Inside(true));
        }
    }
    Ok(if list == before {
        Change::Keep
    } else {
        Change::To(list)
    })
}

#[cfg(test)]
mod tests {
    use tack::{CodeMode, ToolEntry};

    use super::*;

    fn entry(id: &str, codemode: Option<bool>, pinned: Option<bool>) -> ToolEntry {
        ToolEntry {
            id: id.to_owned(),
            namespace: None,
            codemode: codemode.map(CodeMode::Inside),
            pinned,
        }
    }

    async fn moved(tools: Vec<ToolEntry>) -> Vec<ToolEntry> {
        let list = ToolList {
            tools: tools.clone(),
        };
        match move_direct_tools_to_code_mode(list, Cx::new()).await {
            Ok(Change::To(list)) => list.tools,
            Ok(Change::Keep) => tools,
            Err(deny) => panic!("{deny:?}"),
        }
    }

    #[tokio::test]
    async fn moves_direct_tools_and_keeps_question_and_todowrite_direct() {
        let tools = vec![
            entry("read", Some(false), None),
            entry("already_in_code_mode", None, None),
            entry("question", Some(true), Some(true)),
            entry("todowrite", Some(false), None),
        ];

        assert_eq!(
            moved(tools).await,
            vec![
                entry("read", Some(true), None),
                entry("already_in_code_mode", None, None),
                entry("question", Some(false), None),
                entry("todowrite", Some(false), None),
            ]
        );
    }

    #[tokio::test]
    async fn a_list_with_nothing_to_move_is_kept() {
        let list = ToolList {
            tools: vec![
                entry("question", Some(false), None),
                entry("read", Some(true), None),
            ],
        };

        assert_eq!(
            move_direct_tools_to_code_mode(list, Cx::new()).await.ok(),
            Some(Change::Keep)
        );
    }
}
