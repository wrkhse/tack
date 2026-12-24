//! A todo tool whose open items are named to the agent when it stops: one
//! reminder for each list, until the list changes.
//!
//! The user grants the folder the lists are kept in (`--write`), one file
//! for each project.

mod list;
mod remind;

use std::path::{Path as StdPath, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use tack::sandbox::sandbox;
use tack::{
    Content, Cx, Deny, Idle, Need, Nudge, Path, Plugin, Schema, handler, hook, plugin, tool,
};

use list::{Todo, tidy};

/// The todos plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    let needs = [Need::FsRead, Need::FsWrite];

    plugin("todos")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Keeps a todo list, and names what is still open when the agent stops")
        .tools([tool!(todo_write).needs(needs)])
        .hooks([hook!(remind_when_idle).needs(needs)])
        .register(sandbox())
}

/// The arguments of `todo_write`.
#[derive(Deserialize, Schema)]
struct TodoWrite {
    /// The whole list, which replaces the one kept before.
    todos: Vec<Todo>,
}

/// Replace this project's todo list; send every item, finished ones included
#[handler]
async fn todo_write(args: TodoWrite, cx: Cx) -> Result<Content, Deny> {
    let todos = tidy(args.todos);
    let open = todos.iter().filter(|todo| todo.is_open()).count();
    let total = todos.len();
    remind::keep(todos, &cx, &list_file(&cx)?).await?;

    Ok(Content::text(format!("{open} of {total} todos open")))
}

/// Names the open todos when the agent stops, once for each list.
async fn remind_when_idle(idle: Idle, cx: Cx) -> Result<Nudge, Deny> {
    remind::remind(&idle, &cx, &list_file(&cx)?).await
}

/// Where the list of the call's project is kept.
fn list_file(cx: &Cx) -> Result<Path, Deny> {
    let invalid = |reason: &str| Deny::Invalid {
        reason: reason.to_owned(),
    };
    let project = cx.call().project.as_deref();
    let project = project.ok_or_else(|| invalid("the project folder is unknown"))?;
    let folder =
        data_dir().ok_or_else(|| invalid("neither XDG_DATA_HOME nor HOME is an absolute path"))?;

    Ok(Path::from(folder.join(file_name(project))))
}

/// The file name of `project`'s list.
fn file_name(project: &StdPath) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(project.as_os_str().as_encoded_bytes());
    let mut name = digest.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    name.push_str(".json");
    name
}

/// The granted folder: `$XDG_DATA_HOME/todos`, or `~/.local/share/todos`.
fn data_dir() -> Option<PathBuf> {
    let absolute = |key| {
        std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
        .map(|data| data.join("todos"))
}
