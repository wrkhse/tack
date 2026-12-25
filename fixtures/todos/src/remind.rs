//! The kept list, and whether the agent was reminded about it.

use serde::{Deserialize, Serialize};
use tack::{Deny, Idle, Nudge, Path, WriteFiles};

use crate::list::{Todo, reminder_text};

/// What a project's file holds.
#[derive(Deserialize, Serialize)]
struct Kept {
    todos: Vec<Todo>,
    /// Whether the agent was told this list is open. A changed list is
    /// progress, and starts again.
    reminded: bool,
}

/// Keeps `todos` as the list in `file`.
pub async fn keep(todos: Vec<Todo>, files: WriteFiles, file: &Path) -> Result<(), Deny> {
    let reminded = load(files, file)
        .await?
        .is_some_and(|kept| kept.reminded && kept.todos == todos);

    save(&Kept { todos, reminded }, files, file).await
}

/// The reminder for the list in `file`, unless none is open or the agent
/// already had it. tack drops a second nudge for one user message, so that
/// one is left for the next message.
pub async fn remind(idle: &Idle, files: WriteFiles, file: &Path) -> Result<Nudge, Deny> {
    let Some(kept) = load(files, file).await? else {
        return Ok(Nudge::allow());
    };
    let Some(text) = reminder_text(&kept.todos).filter(|_| !kept.reminded && !idle.nudged) else {
        return Ok(Nudge::allow());
    };
    let reminded = Kept {
        reminded: true,
        ..kept
    };
    save(&reminded, files, file).await?;

    Ok(Nudge::say(text))
}

/// The list in `file`: none when it is missing or not a list.
async fn load(files: WriteFiles, file: &Path) -> Result<Option<Kept>, Deny> {
    match files.read_to_string(file).await {
        Ok(text) => Ok(serde_json::from_str(&text).ok()),
        Err(Deny::FsFailed { .. }) => Ok(None),
        Err(deny) => Err(deny),
    }
}

async fn save(kept: &Kept, files: WriteFiles, file: &Path) -> Result<(), Deny> {
    let text = serde_json::to_string(kept).map_err(|error| Deny::Invalid {
        reason: error.to_string(),
    })?;
    files.write(file, &text).await
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tack::Capability;

    use super::*;
    use crate::list::Status;

    /// The original's harness: two projects' lists in a scratch folder.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("todos-test-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch");
            Self(dir)
        }

        fn file(&self, project: &str) -> Path {
            Path::from(self.0.join(project))
        }

        async fn write(&self, project: &str, todos: Vec<Todo>) {
            keep(todos, WriteFiles::given(), &self.file(project))
                .await
                .expect("keep");
        }

        /// The agent stops after a user message: whether it is reminded.
        async fn stops(&self, project: &str) -> bool {
            self.idles(project, false).await != Nudge::allow()
        }

        async fn idles(&self, project: &str, nudged: bool) -> Nudge {
            remind(&Idle { nudged }, WriteFiles::given(), &self.file(project))
                .await
                .expect("remind")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn todo(content: &str, status: Status) -> Todo {
        Todo {
            content: content.to_owned(),
            status,
        }
    }

    fn open() -> Vec<Todo> {
        vec![todo("Backfill old rows", Status::InProgress)]
    }

    fn wider() -> Vec<Todo> {
        vec![
            todo("Backfill old rows", Status::InProgress),
            todo("Update the docs", Status::Pending),
        ]
    }

    #[tokio::test]
    async fn a_finished_turn_with_open_todos_is_reminded() {
        let scratch = Scratch::new("open");
        scratch.write("a", open()).await;

        let Nudge::Say { text } = scratch.idles("a", false).await else {
            panic!("no reminder");
        };
        assert!(
            text.contains("still open:\n- [>] Backfill old rows\n"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn nothing_is_sent_when_no_todo_is_open() {
        let scratch = Scratch::new("done");

        assert!(!scratch.stops("a").await, "no list yet");
        scratch
            .write("a", vec![todo("Backfill old rows", Status::Completed)])
            .await;
        assert!(!scratch.stops("a").await);
    }

    #[tokio::test]
    async fn reminders_stop_after_the_cap_until_the_list_changes() {
        let scratch = Scratch::new("cap");
        scratch.write("a", open()).await;
        assert!(scratch.stops("a").await);
        assert!(!scratch.stops("a").await);

        scratch.write("a", wider()).await;
        assert!(scratch.stops("a").await);

        // Writing the same list again is not progress.
        scratch.write("a", wider()).await;
        assert!(!scratch.stops("a").await);
    }

    #[tokio::test]
    async fn a_list_changed_in_a_nudged_turn_is_reminded_at_the_next_message() {
        let scratch = Scratch::new("nudged");
        scratch.write("a", open()).await;

        assert_eq!(scratch.idles("a", true).await, Nudge::allow());
        assert!(scratch.stops("a").await);
    }

    #[tokio::test]
    async fn each_project_counts_on_its_own() {
        let scratch = Scratch::new("projects");
        scratch.write("a", open()).await;
        scratch.write("b", open()).await;

        assert!(scratch.stops("a").await);
        assert!(!scratch.stops("a").await);
        assert!(scratch.stops("b").await);
    }

    #[tokio::test]
    async fn a_damaged_file_is_no_list_and_the_next_write_replaces_it() {
        let scratch = Scratch::new("damaged");
        std::fs::write(scratch.0.join("a"), "{").expect("damage");

        assert!(!scratch.stops("a").await);
        scratch.write("a", open()).await;
        assert!(scratch.stops("a").await);
    }
}
