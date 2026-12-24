//! The scenarios every snapshot measures, and the workspace they run in.
//!
//! One fixed folder holds a home with a write grant and a small `work`
//! folder; each scenario starts from it freshly prepared, so a scenario's
//! numbers depend only on the plugin.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

/// The folder every scenario runs in. Fixed, because the length of a path
/// shows up in instruction counts.
pub const ROOT: &str = "/tmp/tack-perf";

/// What a person does with the plugin, each measured on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    /// `--mcp`: initialize and list the tools, no call.
    ColdStart,
    ReadTextFile,
    ListDirectory,
    SearchFiles,
    WriteFile,
    CreateDirectory,
    EditFile,
}

impl Scenario {
    pub const ALL: [Self; 7] = [
        Self::ColdStart,
        Self::ReadTextFile,
        Self::ListDirectory,
        Self::SearchFiles,
        Self::WriteFile,
        Self::CreateDirectory,
        Self::EditFile,
    ];

    /// The scenario's name in snapshots and benchmark ids.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ColdStart => "cold_start",
            Self::ReadTextFile => "read_text_file",
            Self::ListDirectory => "list_directory",
            Self::SearchFiles => "search_files",
            Self::WriteFile => "write_file",
            Self::CreateDirectory => "create_directory",
            Self::EditFile => "edit_file",
        }
    }

    /// The tool and its arguments, or `None` for the cold start.
    #[must_use]
    pub fn call(self) -> Option<(&'static str, Value)> {
        let work = Path::new(ROOT).join("work");
        let at = |name: &str| work.join(name).display().to_string();
        let args = match self {
            Self::ColdStart => return None,
            Self::ReadTextFile => json!({"path": at("notes.md")}),
            Self::ListDirectory => json!({"path": at("")}),
            Self::SearchFiles => json!({"path": at(""), "pattern": "**/*.md"}),
            Self::WriteFile => json!({"path": at("new.md"), "content": "hello\n"}),
            Self::CreateDirectory => json!({"path": at("made")}),
            Self::EditFile => {
                json!({"path": at("notes.md"), "edits": [{"oldText": "beta", "newText": "BETA"}]})
            }
        };
        Some((self.name(), args))
    }

    /// The front's standard input: an MCP session that initializes, then
    /// lists the tools or makes the call.
    #[must_use]
    pub fn mcp_input(self) -> String {
        let last = self.call().map_or_else(
            || json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
            |(name, arguments)| {
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                       "params": {"name": name, "arguments": arguments}})
            },
        );
        let lines = [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "tack-perf", "version": "1"},
            }}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            last,
        ];
        lines.iter().map(|line| line.to_string() + "\n").collect()
    }

    /// The worker's standard input: the one request line the front sends.
    #[must_use]
    pub fn worker_input(self) -> Option<String> {
        self.call().map(|(tool, args)| {
            format!("{}\n", json!({"tool": tool, "args": args, "project": ROOT}))
        })
    }
}

/// The plugin and the sandbox launcher, built in one profile folder.
#[derive(Debug, Clone)]
pub struct Binaries {
    pub filesystem: PathBuf,
    pub tack_exec: PathBuf,
}

impl Binaries {
    /// The binaries in `profile`, such as `target/release`.
    ///
    /// # Errors
    ///
    /// `NotFound` naming the binary that is not built.
    pub fn in_profile(profile: &Path) -> io::Result<Self> {
        let found = |name: &str| {
            let path = profile.join(name);
            if path.is_file() {
                Ok(path)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "{} is not built: cargo build --release -p filesystem -p tack-exec",
                        path.display()
                    ),
                ))
            }
        };
        Ok(Self {
            filesystem: found("filesystem")?,
            tack_exec: found("tack-exec")?,
        })
    }

    /// The release binaries of this workspace's target folder: the
    /// `CARGO_TARGET_DIR` this crate was built with, or `target/`.
    ///
    /// # Errors
    ///
    /// As [`Binaries::in_profile`].
    pub fn release() -> io::Result<Self> {
        let target = option_env!("CARGO_TARGET_DIR").map_or_else(
            || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"),
            PathBuf::from,
        );
        Self::in_profile(&target.join("release"))
    }

    /// The front, with the workspace's home, reading an MCP session.
    #[must_use]
    pub fn front(&self) -> Command {
        let mut command = Command::new(&self.filesystem);
        command.arg("--mcp");
        with_home(&mut command);
        command
    }

    /// The worker run directly, without `tack-exec`'s sandbox.
    #[must_use]
    pub fn worker(&self) -> Command {
        let mut command = Command::new(&self.filesystem);
        command.arg("--tack-worker");
        with_home(&mut command);
        command
    }
}

fn with_home(command: &mut Command) {
    command.env("HOME", home()).env_remove("XDG_CONFIG_HOME");
}

/// The workspace's home, which holds the grants.
#[must_use]
pub fn home() -> PathBuf {
    Path::new(ROOT).join("home")
}

/// Recreates `root` with an empty `home` and the `work` folder, which it
/// returns.
fn layout(root: &Path) -> io::Result<PathBuf> {
    if root.exists() {
        fs::remove_dir_all(root)?;
    }
    fs::create_dir_all(root.join("home"))?;
    fill(root)
}

/// Recreates the `work` folder of `root`, which it returns.
fn fill(root: &Path) -> io::Result<PathBuf> {
    let work = root.join("work");
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir_all(work.join("sub"))?;
    fs::write(work.join("notes.md"), "alpha\nbeta\ngamma\n")?;
    fs::write(work.join("sub/deep.md"), "deep\n")?;
    fs::write(work.join("sub/skip.txt"), "skip\n")?;
    Ok(work)
}

/// Recreates the workspace: a home granting `work` for writing, and `work`
/// holding `notes.md` and `sub/` with two files.
///
/// # Errors
///
/// A file system error, or `filesystem grant` failing.
pub fn prepare(binaries: &Binaries) -> io::Result<()> {
    let work = layout(Path::new(ROOT))?;
    let mut grant = Command::new(&binaries.filesystem);
    grant.args(["grant", "--write"]).arg(&work);
    with_home(&mut grant);
    let out = grant.output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "filesystem grant: {}",
            String::from_utf8_lossy(&out.stderr)
        )))
    }
}

/// Recreates only the prepared workspace's `work`, as a call needs that
/// follows one that changed it.
///
/// # Errors
///
/// A file system error.
pub fn refill() -> io::Result<()> {
    fill(Path::new(ROOT)).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed by the test.
    pub fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tack-perf-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    #[test]
    fn every_scenario_but_the_cold_start_calls_its_own_tool() {
        let names: Vec<&str> = Scenario::ALL
            .iter()
            .map(|scenario| scenario.name())
            .collect();
        assert_eq!(
            names,
            [
                "cold_start",
                "read_text_file",
                "list_directory",
                "search_files",
                "write_file",
                "create_directory",
                "edit_file"
            ]
        );
        assert_eq!(Scenario::ColdStart.call(), None);
        assert_eq!(Scenario::ColdStart.worker_input(), None);
        for scenario in &Scenario::ALL[1..] {
            let (tool, args) = scenario.call().expect("a call");
            assert_eq!(tool, scenario.name());
            assert!(
                args["path"]
                    .as_str()
                    .expect("path")
                    .starts_with("/tmp/tack-perf/work/"),
                "{args}"
            );
        }
        let (_, edit) = Scenario::EditFile.call().expect("a call");
        assert_eq!(edit["edits"][0]["oldText"], "beta");
        let (_, write) = Scenario::WriteFile.call().expect("a call");
        assert_eq!(write["content"], "hello\n");
        let (_, search) = Scenario::SearchFiles.call().expect("a call");
        assert_eq!(search["pattern"], "**/*.md");
    }

    #[test]
    fn the_front_reads_an_mcp_session_and_the_worker_one_request() {
        let lines = |text: String| -> Vec<Value> {
            assert!(text.ends_with('\n'));
            text.lines()
                .map(|line| serde_json::from_str(line).expect("JSON"))
                .collect()
        };
        let list = lines(Scenario::ColdStart.mcp_input());
        assert_eq!(list.len(), 3);
        assert_eq!(list[0]["method"], "initialize");
        assert_eq!(list[1]["method"], "notifications/initialized");
        assert_eq!(list[2]["method"], "tools/list");

        let call = lines(Scenario::ReadTextFile.mcp_input());
        assert_eq!(call[2]["method"], "tools/call");
        assert_eq!(call[2]["id"], 2);
        assert_eq!(call[2]["params"]["name"], "read_text_file");
        assert_eq!(
            call[2]["params"]["arguments"]["path"],
            "/tmp/tack-perf/work/notes.md"
        );

        let worker = lines(Scenario::ReadTextFile.worker_input().expect("a request"));
        assert_eq!(
            worker,
            [
                json!({"tool": "read_text_file", "args": {"path": "/tmp/tack-perf/work/notes.md"}, "project": "/tmp/tack-perf"})
            ]
        );
    }

    #[test]
    fn binaries_are_found_in_a_profile_folder_or_named_when_missing() {
        let dir = scratch("profile");
        let missing = Binaries::in_profile(&dir).expect_err("nothing built");
        assert!(
            missing.to_string().contains("filesystem is not built"),
            "{missing}"
        );
        fs::write(dir.join("filesystem"), "").expect("filesystem");
        let missing = Binaries::in_profile(&dir).expect_err("no tack-exec");
        assert!(
            missing.to_string().contains("tack-exec is not built"),
            "{missing}"
        );
        fs::write(dir.join("tack-exec"), "").expect("tack-exec");
        let found = Binaries::in_profile(&dir).expect("both built");
        assert_eq!(found.filesystem, dir.join("filesystem"));
        assert_eq!(found.tack_exec, dir.join("tack-exec"));
        assert!(
            Binaries::release()
                .is_ok_and(|binaries| binaries.filesystem.ends_with("release/filesystem"))
                || Binaries::release().is_err_and(|error| error.to_string().contains("release/"))
        );

        let args = |command: &Command| -> Vec<String> {
            command
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect()
        };
        assert_eq!(args(&found.front()), ["--mcp"]);
        assert_eq!(args(&found.worker()), ["--tack-worker"]);
        let envs: Vec<_> = found
            .front()
            .get_envs()
            .map(|(key, value)| (key.to_owned(), value.map(ToOwned::to_owned)))
            .collect();
        assert!(
            envs.contains(&("HOME".into(), Some(home().into()))),
            "{envs:?}"
        );
        assert!(envs.contains(&("XDG_CONFIG_HOME".into(), None)), "{envs:?}");
        assert_eq!(home(), Path::new("/tmp/tack-perf/home"));
        fs::remove_dir_all(dir).expect("clean up");
    }

    #[test]
    fn layout_recreates_the_workspace_from_nothing() {
        let root = scratch("layout");
        fs::write(root.join("left-over"), "x").expect("left over");
        let work = layout(&root).expect("layout");
        assert_eq!(work, root.join("work"));
        assert!(!root.join("left-over").exists());
        assert!(root.join("home").is_dir());
        assert_eq!(
            fs::read_to_string(work.join("notes.md")).expect("notes"),
            "alpha\nbeta\ngamma\n"
        );
        assert_eq!(
            fs::read_to_string(work.join("sub/deep.md")).expect("deep"),
            "deep\n"
        );
        assert_eq!(
            fs::read_to_string(work.join("sub/skip.txt")).expect("skip"),
            "skip\n"
        );
        fs::remove_dir_all(&root).expect("clean up");
        assert!(layout(&root).is_ok(), "a missing root is created");
        fs::write(root.join("home/kept"), "x").expect("kept");
        fs::write(work.join("notes.md"), "changed").expect("changed");
        fs::create_dir(work.join("made")).expect("made");
        fill(&root).expect("fill");
        assert!(root.join("home/kept").exists());
        assert!(!work.join("made").exists());
        assert_eq!(
            fs::read_to_string(work.join("notes.md")).expect("notes"),
            "alpha\nbeta\ngamma\n"
        );
        fs::remove_dir_all(root).expect("clean up");
    }
}
