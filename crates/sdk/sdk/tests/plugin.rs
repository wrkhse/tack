//! A plugin definition is checked before it is served.

use std::path::Path;
use std::process::Command;

use incur::Schema;
use serde::Deserialize;
use tack_core::Grants;
use tack_core::{Content, Deny, Need};
use tack_plugin::{
    BuildError, Commands, Cx, Extension, Failure, Host, Isolation, IsolationError, Tool, handler,
    plugin, tool,
};

#[derive(Deserialize, Schema)]
struct Noop {}

/// Create a file, or overwrite one
#[handler]
async fn write_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

/// Read a file as UTF-8 text
#[handler]
async fn read_text_file(_: Noop, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text("ok"))
}

/// An isolation that starts the worker as is; the build only checks one is there.
struct Unconfined;

impl Isolation for Unconfined {
    fn command(&self, _: &Grants, worker: &Path, args: &[&str]) -> Result<Command, IsolationError> {
        let mut command = Command::new(worker);
        command.args(args);
        Ok(command)
    }
}

#[test]
fn duplicate_tool_fails_the_build_by_name() {
    let result = plugin("filesystem")
        .tools([
            tool!(read_text_file),
            tool!(write_file).needs([Need::FsWrite]),
            tool!(write_file).needs([Need::FsWrite]),
        ])
        .register(Unconfined)
        .build();

    let Err(error) = result else {
        panic!("a duplicate tool must not build");
    };
    assert_eq!(
        error,
        BuildError::DuplicateTool {
            plugin: "filesystem",
            tool: "write_file"
        }
    );
    assert_eq!(
        error.to_string(),
        "filesystem: tool write_file declared twice"
    );
}

#[test]
fn a_tool_named_as_a_command_every_plugin_has_fails_the_build_by_name() {
    for name in ["friction_log", "grant"] {
        let result = plugin("filesystem")
            .tools([tool!(write_file), Tool::new(name, write_file)])
            .register(Unconfined)
            .build();

        let Err(error) = result else {
            panic!("{name} must not build");
        };
        assert_eq!(
            error.to_string(),
            format!("filesystem: tool {name} has the name of a command every plugin has")
        );
    }
}

/// An extension that adds the command it names.
struct Adds(&'static str);

impl Extension for Adds {
    fn name(&self) -> &'static str {
        "adds"
    }

    fn commands(&self, cli: &mut Commands<'_>) {
        cli.add(self.0, "Does nothing", |(): (), _: Host| async {
            Ok::<_, Failure>("done")
        });
    }
}

#[test]
fn an_extension_command_whose_name_is_taken_fails_the_build_naming_both_owners() {
    let build = |names: &[&'static str]| {
        names
            .iter()
            .fold(
                plugin("p").tools([tool!(write_file)]).register(Unconfined),
                |plugin, name| plugin.register(Adds(name)),
            )
            .build()
            .err()
            .map(|error| error.to_string())
    };

    assert_eq!(build(&["sync", "watch"]), None);
    assert_eq!(
        build(&["grant"]).as_deref(),
        Some("p: command grant is both tack's and extension adds's")
    );
    assert_eq!(
        build(&["write-file"]).as_deref(),
        Some("p: command write-file is both tool write_file's and extension adds's")
    );
    assert_eq!(
        build(&["sync", "sync"]).as_deref(),
        Some("p: command sync is both extension adds's and extension adds's")
    );
}

#[test]
fn a_plugin_without_a_sandbox_fails_the_build_by_name() {
    let result = plugin("filesystem")
        .tools([tool!(write_file).needs([Need::FsWrite])])
        .build();

    let Err(error) = result else {
        panic!("a plugin without a sandbox must not build");
    };
    assert_eq!(
        error,
        BuildError::MissingSandbox {
            plugin: "filesystem"
        }
    );
    assert_eq!(
        error.to_string(),
        "filesystem: missing sandbox: add `.register(sandbox())`"
    );
}

#[test]
fn a_plugin_carries_its_name_version_and_description() {
    let bare = plugin("filesystem");
    let full = plugin("filesystem")
        .version("1.2.3")
        .describe("File tools confined to granted folders");

    assert_eq!(
        (bare.name(), bare.version_number(), bare.description()),
        ("filesystem", None, None)
    );
    assert_eq!(
        (full.name(), full.version_number(), full.description()),
        (
            "filesystem",
            Some("1.2.3"),
            Some("File tools confined to granted folders")
        )
    );
}

#[test]
fn distinct_tools_build_with_their_needs_and_isolation() {
    let built = plugin("filesystem")
        .tools([
            tool!(read_text_file).needs([Need::FsRead]),
            tool!(write_file).needs([Need::FsWrite]),
        ])
        .register(Unconfined)
        .build();

    let Ok(built) = built else {
        panic!("distinct tools must build");
    };
    let names: Vec<_> = built
        .tools
        .iter()
        .map(|t| (t.command_name(), t.required().to_vec()))
        .collect();
    assert_eq!(
        names,
        [
            ("read-text-file".to_owned(), vec![Need::FsRead]),
            ("write-file".to_owned(), vec![Need::FsWrite]),
        ]
    );
    let command = built
        .isolation
        .command(&Grants::default(), Path::new("/bin/worker"), &["--x"]);
    assert_eq!(
        command.map(|c| c.get_program().to_os_string()),
        Ok("/bin/worker".into())
    );
}

#[derive(Deserialize, Schema)]
struct Described {
    /// Where.
    path: String,
}

/// Do it
#[handler]
async fn described(args: Described, _: Cx) -> Result<Content, Deny> {
    Ok(Content::text(args.path))
}

#[test]
fn a_tool_reports_its_description_and_input_schema() {
    let tool = tool!(described);
    let plain = Tool::new("write_file", write_file);
    let overridden = tool!(write_file).describe("Write it");

    assert_eq!(tool.description(), Some("Do it"));
    assert_eq!(plain.description(), None);
    assert_eq!(overridden.description(), Some("Write it"));
    let schema = tool.input_schema();
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["required"], serde_json::json!(["path"]));
    assert_eq!(schema["properties"]["path"]["description"], "Where.");
}

async fn gate(_: tack_plugin::ToolBefore, _: Cx) -> Result<tack_plugin::Verdict, Deny> {
    Ok(tack_plugin::Verdict::allow())
}

#[test]
fn a_hook_answered_twice_fails_the_build_by_name() {
    let result = plugin("guard")
        .hooks([tack_plugin::hook!(gate), tack_plugin::hook!(gate)])
        .register(Unconfined)
        .build();

    let Err(error) = result else {
        panic!("a hook answered twice must not build");
    };
    assert_eq!(error.to_string(), "guard: hook ToolBefore answered twice");
}

#[test]
fn hook_names_its_handler_and_the_hook_its_payload_names() {
    let handler = tack_plugin::hook!(gate);

    assert_eq!(handler.name(), "gate");
    assert_eq!(handler.hook(), tack_plugin::HookName::ToolBefore);
    assert!(!handler.observed());
    assert!(tack_plugin::hook!(gate).observe().observed());
}
