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
    /// Take away the folders given with --read and --write.
    #[serde(default)]
    remove: bool,
}

/// One granted folder, as `grant` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    need: &'static str,
    folder: String,
}

/// `grant` lists the grants; `--read` and `--write` add folders first, and
/// with `--remove` take them away.
pub fn command(file: GrantsFile) -> Command {
    Command::new()
        .description(
            "List granted folders; --read and --write grant more, --remove takes them away",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let read = c.options.read.unwrap_or_default();
                let write = c.options.write.unwrap_or_default();
                let grants = if read.is_empty() && write.is_empty() {
                    file.load()
                } else if c.options.remove {
                    file.take(&read, &write)
                } else {
                    file.give(&read, &write)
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

    read.chain(write)
        .map(|(need, folder)| Row {
            need,
            folder: folder.display().to_string(),
        })
        .collect()
}

fn incur_error(error: &GrantError) -> incur::Error {
    incur::Error::new(error.code(), error.to_string())
}
