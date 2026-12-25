# Plugin SDK

The Rust SDK a tack plugin is written with. A plugin imports it through the
`tack` facade (`crates/tack`).

| Crate        | Package                 | Role                                                                                               |
| ------------ | ----------------------- | -------------------------------------------------------------------------------------------------- |
| `sdk/`       | `tack_plugin`           | `plugin()`, `tool!`, `Tool`, `Cx`, `ReadFiles`, `WriteFiles`, `Exec`; re-exports `Isolation`       |
| `cli/`       | `tack_plugin_cli`       | serves a `Plugin` as an incur CLI and `--mcp`, runs each call in a worker; `skills add`, `install` |
| `grants/`    | `tack_plugin_grants`    | `grants.toml`: the folders a user granted, read with hostile-file checks                           |
| `telemetry/` | `tack_plugin_telemetry` | a span per tool call and hook run, and the log that keeps them                                     |
| `friction/`  | `tack_plugin_friction`  | rules that find where the plugin is hard to use, and the entries they leave                        |
| `macros/`    | `tack_plugin_macros`    | `#[handler]`: a handler's doc comment becomes its tool's description                               |

`Need`, `Deny` and `Content` live in `crates/core` (`tack_core`). The sandbox a
plugin registers lives in `crates/extensions/sandbox`, and the daemon in
`crates/extensions/daemon`.

```mermaid
flowchart LR
    D["definition()<br/>plugin + tool! + register(sandbox())"] -->|"build: duplicate names<br/>or no sandbox fail"| C["front: tack_plugin_cli::cli<br/>incur Cli, unsandboxed"]
    G["grants.toml"] -->|"tools whose needs are granted"| C
    C -->|"write-file --path --content<br/>or --mcp tools/call"| C
    C -->|"Isolation::command<br/>tack-exec policy filesystem --tack-worker"| W["worker<br/>tool handler with Cx"]
    C -->|"one JSON request line"| W
    W -->|"files.write"| OS["macOS Seatbelt<br/>Linux Landlock"]
    OS -->|"PermissionDenied → fs_denied path"| W
    W -->|"one JSON reply line"| C
```

```rust,ignore
/// Create a file, or overwrite one
#[tack::handler]
pub async fn write_file(args: WriteFile, _: Cx, files: WriteFiles) -> Result<Content, Deny> { … }

pub fn definition() -> Plugin {
    plugin("filesystem")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("File tools confined to granted folders")
        .tools([tool!(write_file)])
        .register(sandbox())
}

// with .register(sandbox()) on the plugin above

fn main() -> Result<(), tack::ServeError> {
    tack::serve(definition())
}
```

- A tool is named after its handler function; its command is that name in
  kebab case (`write_file` → `write-file`), and its flags are the fields of
  its argument struct, which derives `Schema`.
- The handler's doc comment, read by `#[handler]`, is the tool's description
  in `--help` and MCP `tools/list`; `describe` replaces it. A handler without
  one does not compile.
  The argument struct's own doc comment is not used (incur's `Schema` derive
  drops it), while each field's doc comment describes its flag.
- `--mcp` serves every tool over stdio MCP with direct discovery: each is
  listed by its tool name (`write_file`, as Anthropic's reference server
  names it) with its full input schema. A result's text is the tool's text as
  a JSON string (`"wrote …"`), since incur serializes every command's output
  as JSON; a deny is a tool result with `isError` and `_meta.error.code` set
  to the deny's code. On the CLI the text prints as is.
- A camelCase argument (`#[serde(rename_all = "camelCase")]`) is a kebab-case
  flag: `excludePatterns` is `--exclude-patterns`. A list of objects, such as
  `edit_file`'s `edits`, cannot be given as flags; that tool is for MCP and
  native plugins.
- `skills add` writes one Agent Skill per granted tool,
  `<plugin>-<command>/SKILL.md`, to `~/.agents/skills` (Codex, OpenCode, Pi)
  and Claude Code's `skills` folder (`$CLAUDE_CONFIG_DIR` or `~/.claude`);
  each names the binary by its absolute path. `skills add --remove` deletes
  the folders whose `SKILL.md` it wrote.
- `install <harness>` and `install <harness> --remove` make the granted tools
  native in `opencode`, `claude`, `codex` or `pi`. See
  [cli/src/install/README.md](cli/src/install/README.md).
- `logs` lists the plugin's latest tool calls and hook runs, with how long
  each took and its trace; `--hook`, `--outcome`, `--session` and `--trace`
  narrow it. See [telemetry/README.md](telemetry/README.md).
- `friction` lists where the plugin was hard to use, as its rules found. See
  [friction/README.md](friction/README.md).
- `grant`, `logs`, `telemetry`, `friction`, `skills` and `install` are not
  served over `--mcp`.
- Two tools with one name fail `build` with
  `BuildError::DuplicateTool`, which names the tool, before anything is
  served. A plugin that registered no sandbox fails with
  `BuildError::MissingSandbox`: `missing sandbox: add .register(sandbox())`.
- The binary is two processes. The front (the CLI and `--mcp`) parses and
  checks arguments against each tool's schema and holds the grants; it never
  runs a handler. Each call starts the binary again as a worker,
  `<binary> --tack-worker`, through the registered `Isolation` (for
  `sandbox()`, under `tack-exec` with a policy built from `grants.toml`).
- The worker reads one request line, `{"tool":"write_file","args":{…}}`, and
  writes one reply line, `{"ok":{"text":…}}` or
  `{"err":{"code":…,"message":…}}`, with `"steps":[…]` beside it for what
  `cx.span` timed. Each line is at most 16 MiB, at most four
  workers run at once, and a call settles on the reply or on the worker exiting
  without one (`worker_failed`).
- A call may take 60 seconds, or its tool's or hook's own limit, which the
  request carries as `limit_ms`. `cx.time_left()` says how long is left. At the
  limit `cx.cancelled()` returns and the call has failed with
  `deadline_passed`, whatever it returns; its handler has a second to clean up
  before its worker is killed.
- An extension adds commands to the CLI through `Commands`, for the user alone:
  they are not served over `--mcp`. One whose name is taken fails `build` with
  `BuildError::DuplicateCommand`, which names both owners.
- `TestClock` gives a test a `Cx` whose time passes only when the test says so.
- A worker that cannot start is named: `tack_exec_missing` when `tack-exec`
  is neither beside the binary nor on `PATH`, `sandbox_policy` when a granted
  folder is refused, `worker_spawn` when the process cannot start.
- `version` is what `--version` and MCP `initialize` report.
- A tool, hook or task takes the access it uses as arguments after its `Cx`, up
  to three of `ReadFiles`, `WriteFiles` and `Exec`. Those are its needs. A test
  gets one from `ReadFiles::given()`.
- A tool is a command, and an MCP tool, only when the grants meet its needs:
  `WriteFiles` needs a write folder, `ReadFiles` any folder. Otherwise it is not
  listed, and calling it fails as an unknown command or tool.
- `grant` lists the grants; `grant --write ~/work --read ~/reference` adds
  folders. It is not served over `--mcp`, so an agent cannot widen its own
  grants. See [grants/README.md](grants/README.md).
- A capability does not check access itself: the operating system decides, and
  `PermissionDenied` becomes the deny `fs_denied <path>` (`Deny::fs`, the
  one mapping, in `tack_core`).
