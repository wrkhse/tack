use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_plugin_grants::{Asked, GrantError, Grants, GrantsFile};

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
    /// The name of a secret to grant to use; repeat for more. Its value stays
    /// in Keychain.
    secret: Option<Vec<String>>,
    /// Take away what is given with the other options.
    #[serde(default)]
    remove: bool,
}

/// One granted folder, program, host or secret, as `grant` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    need: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
}

impl Row {
    const fn of(need: &'static str) -> Self {
        Self {
            need,
            path: None,
            host: None,
            secret: None,
        }
    }
}

/// `grant` lists the grants; `--read`, `--write`, `--exec`, `--host` and
/// `--secret` add to them first, and with `--remove` take them away.
pub fn command(file: GrantsFile) -> Command {
    Command::new()
        .description(
            "List granted folders, programs, hosts and secrets; --read, --write, --exec, --host and --secret grant more, --remove takes them away",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let asked = Asked {
                    read: c.options.read.unwrap_or_default(),
                    write: c.options.write.unwrap_or_default(),
                    exec: c.options.exec.unwrap_or_default(),
                    hosts: c.options.host.unwrap_or_default(),
                    secrets: c.options.secret.unwrap_or_default(),
                };
                let grants = if asked == Asked::default() {
                    file.load()
                } else if c.options.remove {
                    file.take(&asked)
                } else {
                    file.give(&asked)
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
            path: Some(path.display().to_string()),
            ..Row::of(need)
        })
        .chain(grants.hosts().iter().map(|host| Row {
            host: Some(host.clone()),
            ..Row::of("Net")
        }))
        .chain(grants.secrets().iter().map(|name| Row {
            secret: Some(name.as_str().to_owned()),
            ..Row::of("Secret")
        }))
        .collect()
}

fn incur_error(error: &GrantError) -> incur::Error {
    incur::Error::new(error.code(), error.to_string())
}
