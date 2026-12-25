# filesystem

The proof plugin: six file tools confined to the folders a user grants, with
the arguments of Anthropic's reference filesystem MCP server. It is one
binary: the CLI and `--mcp` front, and the worker each call runs in under
`tack-exec`.

```mermaid
flowchart LR
    U["filesystem write-file<br/>or --mcp tools/call"] --> F["front: checks arguments"]
    F -->|"tack-exec, grants for the tool's needs"| W["worker: the tool's handler"]
    W -->|"ReadFiles, WriteFiles"| OS["file system"]
    OS -->|"EPERM / EACCES"| W
    W -->|"fs_denied &lt;path&gt;"| F
```

| Module      | Tools                                                   | Takes        |
| ----------- | ------------------------------------------------------- | ------------ |
| `lib.rs`    | `definition()`: the plugin, its tools and `sandbox()`   |              |
| `read.rs`   | `read_text_file` (head or tail lines), `list_directory` | `ReadFiles`  |
| `search.rs` | `search_files`: a glob under a folder, bounded walk     | `ReadFiles`  |
| `write.rs`  | `write_file`, `create_directory`                        | `WriteFiles` |
| `edit.rs`   | `edit_file`: text replacements and a unified diff       | `WriteFiles` |
| `main.rs`   | `tack::serve(definition())`                             |              |

```bash
tack build fixtures/filesystem --target mcp --out dist
dist/filesystem grant --read ~/reference --write ~/work
dist/filesystem write-file --path ~/work/notes.md --content hi
# wrote /Users/me/work/notes.md
dist/filesystem write-file --path ~/reference/notes.md --content hi
# code: fs_denied
```

- A tool is listed only when the grants meet its needs, and its worker gets
  only the access those needs name: a read tool runs with every granted
  folder read-only.
- `search_files` stops after 10 000 matches, 100 000 entries or 64 levels,
  and says so; a folder below the root it cannot read is skipped and counted.
- The tests in `tests/` run the built binary: the tools, the grants, the
  sandbox refusal through the CLI and `--mcp`, and each harness's install.
