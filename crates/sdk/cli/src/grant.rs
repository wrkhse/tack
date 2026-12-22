use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_plugin_grants::{GrantError, Grants, GrantsFile};

/// The arguments of `grant`.
#[derive(Deserialize, Schema)]
struct Options {
    /// A folder to grant for reading; repeat for more.
    read: Option<Vec<String>>,
    /// A folder to grant for reading and writing; repeat for more.
    write: Option<Vec<String>>,
    /// A program to grant to run; repeat for more.
    exec: Option<Vec<String>>,
    /// Take away the folders and programs given with --read, --write and
    /// --exec.
    #[serde(default)]
    remove: bool,
}

/// One granted folder or program, as `grant` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    need: &'static str,
    path: String,
}

/// `grant` lists the grants; `--read`, `--write` and `--exec` add folders
/// and programs first, and with `--remove` take them away.
pub fn command(file: GrantsFile) -> Command {
    Command::new()
        .description(
            "List granted folders and programs; --read, --write and --exec grant more, --remove takes them away",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let read = c.options.read.unwrap_or_default();
                let write = c.options.write.unwrap_or_default();
                let exec = c.options.exec.unwrap_or_default();
                let grants = if [&read, &write, &exec].iter().all(|named| named.is_empty()) {
                    file.load()
                } else if c.options.remove {
                    file.take(&read, &write, &exec)
                } else {
                    file.give(&read, &write, &exec)
                };

                grants
                    .map(|grants| rows(&grants))
                    .map_err(|error| incur_error(&error))
            },
        )
}

fn rows(grants: &Grants) -> Vec<Row> {
    let read = grants.read().iter().map(|folder| ("FsRead", folder));
    let write = grants.write().iter().map(|folder| ("FsWrite", folder));
    let exec = grants.exec().iter().map(|program| ("Exec", program));

    read.chain(write)
        .chain(exec)
        .map(|(need, path)| Row {
            need,
            path: path.display().to_string(),
        })
        .collect()
}

fn incur_error(error: &GrantError) -> incur::Error {
    incur::Error::new(error.code(), error.to_string())
}
