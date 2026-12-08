# tack

tack is a universal agent adapter: one plugin, every harness. Define a plugin
once in Rust, build it for OpenCode, Claude Code, Pi, Codex or any MCP client,
and the same verdicts apply wherever the agent runs.

**Status:** v0.1.0-rc.6 ships the OpenCode, Claude Code, Pi and Codex
adapters. The plugin SDK and modules below are planned, built in slices
S1 to S11 ([plan](https://github.com/wrkhse/tack/issues/1)).

## A plugin

This plugin gives agents file tools confined to the folders the user grants.

```rust
use tack::sandbox::sandbox;
use tack::Need::{FsRead, FsWrite};
use tack::{plugin, tool, Plugin};

pub fn definition() -> Plugin {
    plugin("filesystem")
        .tools([
            tool!(read_text_file).needs([FsRead]),
            tool!(write_file).needs([FsWrite]),
        ])
        .register(sandbox())
}
```

```rust
/// Create a file, or overwrite one.
#[derive(Deserialize, Schema)]
struct WriteFile {
    /// Where to write, inside a granted folder.
    path: tack::Path,
    /// The file's new content.
    content: String,
}

async fn write_file(args: WriteFile, cx: Cx) -> Result<Content, Deny> {
    cx.fs().write(&args.path, &args.content).await?;

    Ok(Content::text(format!("wrote {}", args.path.display())))
}
```

Build it, connect it to a harness and grant it two folders:

```bash
tack build fixtures/filesystem --target mcp --out dist
dist/filesystem install claude
dist/filesystem grant --read ~/reference --write ~/work
```

A write to `~/work/notes.md` succeeds. The operating system's sandbox refuses
a write to `~/reference/notes.md`, and the agent reads
`fs_denied ~/reference/notes.md`.

## Recording

S1's `filesystem`, built with `tack build fixtures/filesystem --target mcp
--out dist` and installed with `filesystem install <harness>`, in four
harnesses with real models. The top pane is the harness; the bottom pane is
`filesystem grant` and the two folders. The agent's write to `work/`, granted
for writing, succeeds; its write to `reference/`, granted only for reading, is
refused by the operating system with `fs_denied`, and `reference/` stays
empty. `scripts/record-s1.sh <harness>` records each one with `termctrl`.

![OpenCode writes work/notes.md, and its write to reference/notes.md is refused with fs_denied](docs/media/s1-opencode.gif)

![Codex writes work/notes.md, and its write to reference/notes.md is refused with fs_denied](docs/media/s1-codex.gif)

![Pi writes work/notes.md, and its write to reference/notes.md is refused with fs_denied](docs/media/s1-pi.gif)

![Claude Code writes work/notes.md, and its write to reference/notes.md is refused with fs_denied](docs/media/s1-claude.gif)

## How it works

```mermaid
flowchart LR
    H["Harness"] -->|"hook or tool call"| A["tack adapter"]
    A -->|"framed call"| P["plugin process<br/>sandboxed"]
    P -->|"verdict or result"| A
    A -->|"native result"| H
```

- **Adapters** turn each harness's events into one framed call and the
  plugin's answer back into the harness's own result. A failure becomes a
  named deny, never an implicit allow.
- **Verdicts** are allow, deny, rewrite, annotate and drop. When several
  plugins answer one hook, the strictest wins.
- **Each plugin is its own program.** Its binary is its CLI, it keeps its own
  grants in `~/.config/<plugin>/`, and it runs its own daemon only when it
  needs one.

## What a plugin gets

Every plugin has the `sdk`: tools, hooks, a typed context per call, its own
CLI, an MCP server, Agent Skills generated from its tools, and tracing.
Everything else is an optional module, one Cargo feature
each.

| Module       | What it adds                                           |
| ------------ | ------------------------------------------------------ |
| `daemon`     | a long-running process, tasks and hooks across plugins |
| `sandbox`    | the operating system confines the plugin to its grants |
| `store`      | typed documents kept across restarts                   |
| `secrets`    | secrets from Keychain, 1Password or the environment    |
| `luau`       | Luau scripts the user can edit while it runs           |
| `js`         | JavaScript scripts                                     |
| `python`     | Python scripts in their own sandboxed process          |
| `gen`        | typed declarations for script authors                  |
| `client`     | a generated client for other programs                  |
| `transports` | HTTP and SSE, for remote daemons                       |

Telemetry is always on: one trace follows a call through every plugin it
touches, to a log file, SQLite or an OpenTelemetry backend.

## Harnesses

| Harness     | Adapter                              | Status       |
| ----------- | ------------------------------------ | ------------ |
| OpenCode    | a server plugin                      | Implemented  |
| Claude Code | a plugin with a hooks module         | Implemented  |
| Pi          | an extension                         | Implemented  |
| Codex       | command hooks and a stdio MCP server | Implemented  |
| MCP         | `<plugin> --mcp`, a stdio server     | Planned (S1) |

## Install

### Release candidate

v0.1.0-rc.6 is a pre-release. Download the tarball for your target from the
[releases page](https://github.com/wrkhse/tack/releases), verify it against
`SHA256SUMS` and follow the release notes, which name everything it runs with.

```bash
TAG=v0.1.0-rc.6
TARGET=aarch64-apple-darwin
base="https://github.com/wrkhse/tack/releases/download/$TAG"

curl -fsSLO "$base/tack-$TAG-$TARGET.tar.gz"
curl -fsSLO "$base/SHA256SUMS"

grep "tack-$TAG-$TARGET.tar.gz" SHA256SUMS | shasum -a 256 -c -
tar -xzf "tack-$TAG-$TARGET.tar.gz"
```

Targets are `aarch64-apple-darwin`, `x86_64-apple-darwin` and
`x86_64-unknown-linux-gnu`.

### From source

```bash
git clone https://github.com/wrkhse/tack.git
cd tack
cargo build --release
```

The toolchain is pinned in `rust-toolchain.toml` (Rust 1.100).

## Roadmap

- [ ] [S1: filesystem over MCP, sandboxed](https://github.com/wrkhse/tack/issues/181)
- [ ] [S2: every adapter carries every hook](https://github.com/wrkhse/tack/issues/182)
- [ ] [S3: telemetry in every plugin](https://github.com/wrkhse/tack/issues/183)
- [ ] [S4: plugin daemons, hooks across plugins](https://github.com/wrkhse/tack/issues/184)
- [ ] [S5: store and secrets](https://github.com/wrkhse/tack/issues/185)
- [ ] [S6: scripts, file layers and trust](https://github.com/wrkhse/tack/issues/186)
- [ ] [S7: the generated client](https://github.com/wrkhse/tack/issues/187)
- [ ] [S8: ui, native in every harness](https://github.com/wrkhse/tack/issues/195)
- [ ] [S9: sourcefed, rebuilt with full parity](https://github.com/wrkhse/tack/issues/188)
- [ ] [S10: Chauffeur, rebuilt with full parity](https://github.com/wrkhse/tack/issues/197)
- [ ] [S11: transports, remote, js, python, signing](https://github.com/wrkhse/tack/issues/189)

## More

[Architecture plan](https://github.com/wrkhse/tack/issues/1) ·
[Plan index](docs/plans/README.md) ·
[Contributing](CONTRIBUTING.md) ·
[Agent guide](AGENTS.md)
