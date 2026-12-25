# tack_plugin_macros

`#[handler]` marks a tool's handler. Its doc comment becomes the tool's
description, which `tool!` reads, so a tool is described once, where it is
written.

```rust
/// Create a file, or overwrite one
#[tack::handler]
pub async fn write_file(args: WriteFile, _: Cx, files: WriteFiles) -> Result<Content, Deny> { … }

tool!(write_file)
```

- The macro adds `mod write_file { pub const DESCRIPTION: &str = … }` beside
  the function; the lines are trimmed and joined by one space.
- A handler without a doc comment does not compile.
- `.describe(…)` on the tool still replaces the description.
- Dependencies: `syn`, `quote` and `proc-macro2`, the parser and token tools
  every Rust proc-macro is built on.
