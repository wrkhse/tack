# tack build

`tack build <plugin-dir> --out <dist> --target <target>` turns a plugin folder
into what a harness loads.

| Module    | Targets                             | Builds                                               |
| --------- | ----------------------------------- | ---------------------------------------------------- |
| `lib.rs`  | `opencode`, `claude`, `pi`, `codex` | a Luau plugin's adapter for that harness             |
| `mcp.rs`  | `mcp`                               | a Rust plugin's one binary, `tack-exec` beside it    |
| `main.rs` | all                                 | parses the command line and prints each path written |

```bash
tack build fixtures/filesystem --target mcp --out dist
# dist/filesystem
# dist/tack-exec
```

`--target mcp` runs `cargo build --release` on the plugin's package, which
must have exactly one binary, then runs it with `--tack-check`: a definition
the SDK refuses fails the build by name, such as
`definition:filesystem: tool write_file declared twice`, before anything is
copied. It copies `tack-exec` from beside `tack`; `PATH` is not searched.
The plugin's sandbox finds `tack-exec` beside its binary, so
`dist/filesystem --mcp` serves its tools confined to the granted folders.

- cargo has 30 minutes and 64 MiB of JSON messages; the check has 30 seconds
  and 64 KiB of output. Past a deadline the process is stopped.

```mermaid
flowchart LR
    T["tack build --target mcp"] -->|"cargo build --release"| C["cargo"]
    C -->|"compiler-artifact executable"| T
    T -->|"filesystem --tack-check"| K["definition check"]
    K -->|"ok"| T
    T -->|"copy"| D["dist/filesystem"]
    T -->|"copy, from beside tack"| E["dist/tack-exec"]
```
