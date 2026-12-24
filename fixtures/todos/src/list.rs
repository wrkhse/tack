//! A todo list, and the reminder that names its open items.

use serde::{Deserialize, Serialize};
use tack::Schema;

/// A todo is clipped to this many bytes.
const TODO_BYTES: usize = 512;

/// Where a todo stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, Schema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    InProgress,
    Completed,
    Cancelled,
}

/// One item of the list.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, Schema)]
pub struct Todo {
    /// What is to be done.
    pub content: String,
    /// Where it stands.
    pub status: Status,
}

impl Todo {
    pub const fn is_open(&self) -> bool {
        matches!(self.status, Status::Pending | Status::InProgress)
    }
}

/// `todos` with each item trimmed and clipped, and the blank ones dropped.
pub fn tidy(todos: Vec<Todo>) -> Vec<Todo> {
    todos
        .into_iter()
        .map(|todo| Todo {
            content: clip_bytes(todo.content.trim(), TODO_BYTES).to_owned(),
            ..todo
        })
        .filter(|todo| !todo.content.is_empty())
        .collect()
}

/// The whole characters of `text` within its first `bytes` bytes.
fn clip_bytes(text: &str, bytes: usize) -> &str {
    text.get(..text.floor_char_boundary(bytes)).unwrap_or(text)
}

/// The reminder naming the open items of `todos`, or `None` when none is open.
pub fn reminder_text(todos: &[Todo]) -> Option<String> {
    let open: Vec<String> = todos
        .iter()
        .filter(|todo| todo.is_open())
        .map(|todo| {
            let mark = if todo.status == Status::InProgress {
                ">"
            } else {
                " "
            };
            format!("- [{mark}] {}", todo.content)
        })
        .collect();

    (!open.is_empty()).then(|| {
        format!(
            "These todos are still open:\n{}\n\
             Continue with the next open item. If the user's request is already complete, \
             update the list with todo_write to mark finished items completed and cancel \
             any that no longer apply, instead of repeating the work.",
            open.join("\n")
        )
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn todo(content: &str, status: Status) -> Todo {
        Todo {
            content: content.to_owned(),
            status,
        }
    }

    #[test]
    fn a_list_is_trimmed_blank_items_are_dropped_and_long_ones_clipped() {
        let todos = tidy(vec![
            todo("  Backfill old rows  ", Status::InProgress),
            todo("   ", Status::Pending),
            todo(&"é".repeat(400), Status::Completed),
        ]);

        let lengths: Vec<_> = todos.iter().map(|t| t.content.chars().count()).collect();
        assert_eq!(lengths, [17, 256]);
        assert_eq!(
            todos.first(),
            Some(&todo("Backfill old rows", Status::InProgress))
        );
    }

    #[test]
    fn a_malformed_list_is_refused_whole() {
        let parse = |list| serde_json::from_value::<Vec<Todo>>(list).ok();

        assert_eq!(
            parse(json!([{ "content": "x", "status": "someday" }])),
            None
        );
        assert_eq!(parse(json!([{ "content": 3, "status": "pending" }])), None);
        assert_eq!(parse(json!("nope")), None);
        assert_eq!(
            parse(json!([{ "content": "x", "status": "pending" }])),
            Some(vec![todo("x", Status::Pending)])
        );
    }

    #[test]
    fn clipping_never_splits_a_character() {
        assert_eq!(clip_bytes("a😀b", 4), "a");
        assert_eq!(clip_bytes("a😀b", 5), "a😀");
    }

    #[test]
    fn the_reminder_names_only_the_open_todos() {
        let text = reminder_text(&[
            todo("Done already", Status::Completed),
            todo("Backfill old rows", Status::InProgress),
            todo("Update the docs", Status::Pending),
        ])
        .expect("a reminder");

        assert!(text.contains("- [>] Backfill old rows\n- [ ] Update the docs"));
        assert!(!text.contains("Done already"));
        assert!(text.contains("mark finished items completed"));
    }
}
