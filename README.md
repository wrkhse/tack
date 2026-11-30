# tack

tack is a universal agent adapter: one plugin, every harness. Write a plugin
once, build it for the agent you use, and the same verdicts apply in OpenCode,
Claude Code, Pi and Codex. Four harness adapters ship in v0.1.0-rc.6.

A plugin is Luau that runs in a barn stall and returns a verdict: allow, deny,
rewrite, annotate or drop. tack's daemon holds no VM; barn runs the plugin and
tack routes each call and its verdict between the harness and the stall.

## A plugin

This one denies `git push` and exposes one tool:

```lua
--!strict
local guardStatus = require("./guard-status")

return {
  name = "safe-push",

  toolBefore = function(payload, ctx)
    if ctx.tool == "shell"
      and string.find(payload.command, "^git push") then
      return ctx.deny("push blocked")
    end
  end,

  tools = { guard_status = guardStatus },
}
```

## Design

tack has one core, extensions its compiler builds in, and connections that
reach each supported harness.

```mermaid
flowchart TB
    subgraph Connections["Connections"]
        OC["OpenCode adapter"]
        CC["Claude Code adapter"]
        PI["Pi adapter"]
        CX["Codex adapter"]
        MCP["MCP server"]
        CLI["CLI"]
        subgraph Extensions["Extensions"]
            BARN["barn<br/>Luau stalls"]
            MODS["modules from git<br/>skills, transports, client, sdk"]
            subgraph Core["Core"]
                ADAPT["universal agent adapter<br/>one plugin, every harness"]
            end
        end
    end

    OC -->|"hook events"| ADAPT
    CC -->|"hook events"| ADAPT
    PI -->|"hook events"| ADAPT
    CX -->|"hook events"| ADAPT
    MCP -->|"tool calls"| ADAPT
    CLI -->|"build and run"| ADAPT
    ADAPT -->|"plugin call, verdict back"| BARN
    ADAPT -->|"loads"| MODS
```

The core is the adapter itself. A plugin is Luau that a barn stall runs, and
it returns a verdict of allow, deny, rewrite, annotate or drop for one hook
call. tack's daemon holds no VM, so a plugin's rules and tools read the same
whichever harness sent the call.

Extensions are modules its compiler builds in: barn for plugin stalls, plus
skills, transports, the client and an opt-in SDK, and modules loaded from git.
They carry a plugin's capabilities, so the core stays one adapter.

Connections are harness adapters for OpenCode, Claude Code, Pi and Codex, an
MCP server, and the CLI. Four adapters ship in v0.1.0-rc.6, so one plugin
builds for any of them:

```bash
tack build fixtures/safe-push --out dist --target codex
```

## Install

### Release candidate (pre-release)

The current build is published as a **pre-release** on the
[releases page](https://github.com/wrkhse/tack/releases). Each release carries
one tarball per target and a single `SHA256SUMS` covering all three. Download
the tarball for your target, verify it, unpack it, and put its three binaries
on your `PATH`:

```bash
TAG=v0.1.0-rc.6
TARGET=x86_64-apple-darwin
base="https://github.com/wrkhse/tack/releases/download/$TAG"

curl -fsSLO "$base/tack-$TAG-$TARGET.tar.gz"
curl -fsSLO "$base/SHA256SUMS"

# Linux (use `shasum -a 256 -c -` on macOS):
grep "tack-$TAG-$TARGET.tar.gz" SHA256SUMS | sha256sum -c -

tar -xzf "tack-$TAG-$TARGET.tar.gz"
export PATH="$PWD:$PATH"
```

Valid targets are `aarch64-apple-darwin`, `x86_64-apple-darwin`, and
`x86_64-unknown-linux-gnu`. The tarball contains three binaries: `tack`,
`tack-daemon` and `tack-hook`. `SHA256SUMS` lists all three tarballs; the
`grep` above checks the one you downloaded.

A Claude mod build sends each guarded Bash call and each tack tool run to
`tack-hook`. This command builds one and prints the paths it emits:

```bash
tack build fixtures/safe-push --out dist --target claude
```

A Pi mod build targets a pinned Pi session:

```bash
tack build fixtures/safe-push --out dist --target pi
```

It emits `dist/pi/extension.js` for the pinned Pi session.

A Codex mod build emits the Codex hook and MCP files under `dist/codex/`:

```bash
tack build fixtures/safe-push --out dist --target codex
```

This is a pre-release for trying the current build, not a stable release.

Plugin stalls are supervised by barn, a separate program installed beside
tack's binaries as three binaries: `barn`, `barn-exec` and
`barn-luau-stall`. tack finds `barn` beside its own executable, and
`TACK_BARN_BIN` overrides that path. tack does not search `PATH`. When the
binary is missing, a hook gets the named deny
`tack: plugin unavailable: barn not found`.

### Releases

Each tack release notes the compatible barn release. Install both tarballs
into the same folder and verify each with the `SHA256SUMS` published beside
it:

```bash
TAG=v0.1.0-rc.6
BARN_TAG=v0.1.0
TARGET=aarch64-apple-darwin
tack_base="https://github.com/wrkhse/tack/releases/download/$TAG"
barn_base="https://github.com/wrkhse/barn/releases/download/$BARN_TAG"

curl -fsSLO "$tack_base/tack-$TAG-$TARGET.tar.gz"
curl -fsSL "$tack_base/SHA256SUMS" -o tack.SHA256SUMS
curl -fsSLO "$barn_base/barn-$BARN_TAG-$TARGET.tar.gz"
curl -fsSL "$barn_base/SHA256SUMS" -o barn.SHA256SUMS

grep "tack-$TAG-$TARGET.tar.gz" tack.SHA256SUMS | shasum -a 256 -c -
grep "barn-$BARN_TAG-$TARGET.tar.gz" barn.SHA256SUMS | shasum -a 256 -c -

tar -xzf "tack-$TAG-$TARGET.tar.gz"
tar -xzf "barn-$BARN_TAG-$TARGET.tar.gz"
export PATH="$PWD:$PATH"
```

### Homebrew

`brew install tack` pulls in the barn formula the way `brew install sourcefed`
does. Because a formula may install behind a symlink into its Cellar, set
`TACK_BARN_BIN` to the absolute path of that formula's barn binary. tack does
not search `PATH`.

### Release plan

The release workflow publishes tack and barn separately. tack's release notes
name the barn version the wiring was tested with. tack adds no new production
dependency for this.

### From source

Clone the repository and build the workspace with the pinned toolchain in
`rust-toolchain.toml` (Rust 1.100):

```bash
git clone https://github.com/wrkhse/tack.git
cd tack
cargo build --release
```

Build the example plugin with
`target/release/tack build fixtures/safe-push --out dist`.

## More

[Plan index](docs/plans/README.md) ·
[Source SDK](docs/plans/source-sdk.md) ·
[Architecture](https://github.com/wrkhse/tack/issues/1) ·
[Agent guide](AGENTS.md)

## Roadmap

- [ ] Source SDK poll hook ([plan](docs/plans/source-sdk.md),
      [tack#148](https://github.com/wrkhse/tack/pull/148))
- [ ] MCP server ([tack#1](https://github.com/wrkhse/tack/issues/1))
- [ ] Move tack's Luau crate into barn
      ([barn#23](https://github.com/wrkhse/barn/issues/23))
- [ ] CLI split and clap adoption
- [ ] Telemetry module ([tack#90](https://github.com/wrkhse/tack/issues/90))
- [ ] Reload ([tack#99](https://github.com/wrkhse/tack/issues/99))
- [ ] Skills ([tack#8](https://github.com/wrkhse/tack/issues/8))
- [ ] Client ([tack#17](https://github.com/wrkhse/tack/issues/17))
- [ ] Transports ([tack#22](https://github.com/wrkhse/tack/issues/22))
