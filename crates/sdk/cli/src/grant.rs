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
    /// A host to grant to reach, such as api.github.com; repeat for more.
    host: Option<Vec<String>>,
    /// Take away what is given with --read, --write, --exec and --host.
    #[serde(default)]
    remove: bool,
}

/// One granted folder, program or host, as `grant` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    need: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
}

/// `grant` lists the grants; `--read`, `--write`, `--exec` and `--host`
/// add to them first, and with `--remove` take them away.
pub fn command(file: GrantsFile) -> Command {
    Command::new()
        .description(
            "List granted folders, programs and hosts; --read, --write, --exec and --host grant more, --remove takes them away",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let read = c.options.read.unwrap_or_default();
                let write = c.options.write.unwrap_or_default();
                let exec = c.options.exec.unwrap_or_default();
                let hosts = c.options.host.unwrap_or_default();
                let grants = if [&read, &write, &exec, &hosts].iter().all(|named| named.is_empty()) {
                    file.load()
                } else if c.options.remove {
                    file.take(&read, &write, &exec, &hosts)
                } else {
                    file.give(&read, &write, &exec, &hosts)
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
            path: Some(path.display().to_string()),
            host: None,
        })
        .chain(grants.hosts().iter().map(|host| Row {
            need: "Net",
            path: None,
            host: Some(host.clone()),
        }))
        .collect()
}

fn incur_error(error: &GrantError) -> incur::Error {
    incur::Error::new(error.code(), error.to_string())
}
