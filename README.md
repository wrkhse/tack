# Tack

**Write a plugin for coding agents once, and use it in Claude Code, OpenCode, Codex and Pi.**

A plugin is one small program written in [Blood](https://github.com/anomalyco/blood). Tack is the library inside it, so the
people who use a plugin install only the plugin.

**Status:** early. Blood itself is still changing, and nothing here has been released yet.

## A plugin

```bash
tack new notes
```

This makes `notes/notes.blood`, a complete plugin with one tool:

```blood
/// Say here what notes is for.
namespace notes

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

## Plugins in this repository

| Plugin                         | What it does                                                                     |
| ------------------------------ | -------------------------------------------------------------------------------- |
| [Sourcefed](plugins/sourcefed) | Watches GitHub, Jira, Slack, feeds and schedules, and brings events to the agent |
| [Chauffeur](plugins/chauffeur) | Keeps agents to your rules, which are small Lua files                            |
| `files`                        | Reads and writes text files in the project                                       |
| `todos`                        | Keeps a to-do list in the project                                                |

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
file named after it in `~/.config/tack/hooks/`, or in `.tack/hooks/` of a project after `tack trust`:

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

## Tokens

A plugin's keys are kept with `tack token NAME`, which takes the key on standard input:

```bash
pbpaste | tack token model
```

- **On macOS the key goes in your Keychain,** as the password of service `tack` and account `NAME`, and nowhere else. Keychain may ask
  you once whether tack can read it.
- **On Linux, or with `TACK_KEYCHAIN=none`, it is the file `~/.tack/tokens/NAME`,** which only you can read. A key you put there
  yourself still works on macOS.
- **No plugin or script is given a key.** Tack hands it to `curl` on its input, never in arguments or the environment, and hides it
  in `logs` and in traces that are sent.

`tack token` lists the names and where each is kept, and `tack token NAME --remove` takes one away.

## Build it

You need Blood, a C compiler, and on Linux also `musl-dev` and `lld`.

```bash
./build.sh out
out/chauffeur install claude
```

`out` then holds `tack` and the four plugins. They run on macOS 15 or later and on Linux, on arm64 and x86_64.

## More

[Known limits](docs/limits.md) · [Contributing](CONTRIBUTING.md) · [Licence](LICENSE)
