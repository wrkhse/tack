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
must have exactly one binary, and copies `tack-exec` from beside `tack` (else
from `PATH`). The plugin's sandbox finds `tack-exec` beside its binary, so
`dist/filesystem --mcp` serves its tools confined to the granted folders.

```mermaid
flowchart LR
    T["tack build --target mcp"] -->|"cargo build --release"| C["cargo"]
    C -->|"compiler-artifact executable"| T
    T -->|"copy"| D["dist/filesystem"]
    T -->|"copy, from beside tack"| E["dist/tack-exec"]
```
