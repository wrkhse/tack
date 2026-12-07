# Plugin SDK

The Rust SDK a tack plugin is written with. A plugin imports it through the
`tack` facade (`crates/tack`).

| Crate  | Package           | Role                                                           |
| ------ | ----------------- | -------------------------------------------------------------- |
| `sdk/` | `tack_plugin`     | `plugin()`, `tool!`, `Tool`, `Cx` with `cx.fs()`, `tack::Path` |
| `cli/` | `tack_plugin_cli` | serves a `Plugin` as an incur CLI and `--mcp`, one per tool    |

`Need`, `Deny` and `Content` live in `crates/core` (`tack_core`).

```mermaid
flowchart LR
    D["definition()<br/>plugin + tool!"] -->|"into_tools: duplicate names fail"| C["tack_plugin_cli::cli<br/>incur Cli"]
    C -->|"write-file --path --content"| H["tool handler<br/>with Cx"]
    C -->|"--mcp: tools/call write-file"| H
    H -->|"cx.fs().write"| OS["operating system"]
    OS -->|"PermissionDenied → fs_denied path"| H
```

```rust,ignore
pub fn definition() -> Plugin {
    plugin("filesystem")
        .describe("File tools confined to granted folders")
        .tools([tool!(write_file)
            .describe("Create a file, or overwrite one")
            .needs([FsWrite])])
}

fn main() -> Result<(), tack::BuildError> {
    tack::serve(definition())
}
```

- A tool is named after its handler function; its command is that name in
  kebab case (`write_file` → `write-file`), and its flags are the fields of
  its argument struct, which derives `Schema`.
- `describe` is the tool's description in `--help` and MCP `tools/list`;
  the argument struct's own doc comment is not used (incur's `Schema` derive
  drops it), while each field's doc comment describes its flag.
- `--mcp` serves every tool over stdio MCP with direct discovery: each is
  listed by its command name with its full input schema. A result's text is
  its `Content` as JSON (`{"text":"wrote …"}`), as incur serializes it; a deny is a
  tool result with `isError` and `_meta.error.code` set to the deny's code.
- Two tools with one name fail `into_tools` with
  `BuildError::DuplicateTool`, which names the tool, before anything is
  served.
- `cx.fs()` does not check access itself: the operating system decides, and
  `PermissionDenied` becomes the deny `fs_denied <path>`.
