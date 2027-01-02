# Tack

**Write a plugin for coding agents once, and use it in Claude Code, OpenCode, Codex and Pi.**

A plugin is one small program written in [Blood](https://github.com/anomalyco/blood). Tack is the library inside it, so the
people who use a plugin install only the plugin.

**Status:** early. Blood itself is still changing, so a plugin may need changes to build with a newer Tack.

## Install

```bash
curl -fsSL https://github.com/wrkhse/tack/releases/latest/download/install.sh | sh
```

This puts Tack in `~/.local/share/tack` and links it in `~/.local/bin`; run it again for a newer one. To build plugins you also need
[Blood](https://github.com/anomalyco/blood), which fetches the version Tack asks for, and a C compiler: on macOS
`xcode-select --install`, on Linux `git`, `clang`, `lld` and `musl-dev`. It runs on macOS 15 or later and on Linux, on arm64 and x86_64.

Know this first:

- **A repository you clone can run scripts.** Once a plugin is installed, the hook files, rules and sources in a project's `.tack` folder run as
  soon as an agent works there, without asking you. They can approve the agent's commands.
- **The programs are not signed by Apple.** macOS stops one downloaded in a browser. One fetched with `curl` or `gh` runs.

## A plugin

```bash
tack new notes
```

This makes `notes/manifest.json`, which says what the plugin is for, and `notes/hello.tool.blood`, its one tool:

```blood
/// Say hello to someone
@derive(tack.ReadTool)
pub fn hello(name: str) -> str { "hello $name" }
```

Build it, try it, and give it to an agent:

```bash
tack build notes
notes/build/notes hello --name Bo
notes/build/notes install claude      # or opencode, codex, pi
```

[Writing a plugin](docs/plugins.md) covers tools, hooks, screens, background work, scripts and releases.

## Plugins

| Plugin                                                      | What it does                                                                                                       |
| ----------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| [`files`](plugins/files)                                    | Reads and writes text files in the project                                                                         |
| [`todos`](plugins/todos)                                    | Keeps a to-do list in the project                                                                                  |
| [Sourcefed](https://github.com/wrkhse/sourcefed/tree/blood) | Watches GitHub, Jira, Slack, feeds and schedules, and brings events to the agent. A preview, in its own repository |
| [Chauffeur](https://github.com/wrkhse/chauffeur/tree/blood) | Keeps agents to your rules, which are small Lua files. A preview, in its own repository                            |

## How it works

```mermaid
flowchart LR
    A[Agent] --> S[sourcefed]
    A --> C[chauffeur]
    A --> F[files]
    S <--> D[shared daemon<br>started by whichever needs it first]
    D --> B[(saved events<br>and positions)]
    S -.->|asks about each event| C
```

- **Each plugin is its own program.** It is a command for people, an MCP server for agents, and it answers the agent's hooks.
- **A plugin's code reaches only what Tack gives it.** Code that opens a file or a connection by itself does not compile.
- **Plugins with background work share one daemon.** It saves, passes on and restarts work, and never runs a plugin's code itself.
- **Everything is kept in `~/.tack`,** including a log of each file a plugin reads or writes.

## Hooks of your own

Every hook has a name, such as `agent.before` or `sourcefed.event`. You can answer one without writing a plugin by putting a
file named after it in `~/.config/tack/hooks/`, or in `.tack/hooks/` of a project:

```json
[
  {
    "when": { "tool": "shell", "text": "git push" },
    "then": { "refuse": "Ask me first." }
  }
]
```

A `.lua` file in its place defines `function answer(ctx, seen)` and returns a table such as `{ tell = "Run the tests." }`.
A broken file is ignored and reported in `tack logs`, and every answer from a file shows there too. A project can add answers,
but cannot replace yours.

## Build it from here

You need the same as for building plugins.

```bash
./build.sh out
out/todos install claude
```

`out` then holds `tack`, `files` and `todos`, and two plugins that only the tests use.

## More

[Known limits](docs/limits.md) · [Contributing](CONTRIBUTING.md) · [Licence](LICENSE)
