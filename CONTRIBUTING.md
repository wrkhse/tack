# Contributing

## Set up

Install [Blood](https://github.com/anomalyco/blood) and turn on the commit hook, which formats the files you commit:

```bash
git config core.hooksPath .githooks
```

It formats Markdown, JSON, YAML and JavaScript with [tidy](https://github.com/lukeed/tidy). Blood files are formatted with [Bloodier](https://github.com/onurceri/bloodier), a community project, which needs Node.js.

## Where things are

| Folder        | What it holds                                                                    |
| ------------- | -------------------------------------------------------------------------------- |
| `cli`         | The `tack` command                                                               |
| `lib/sdk`     | What a plugin's author uses                                                      |
| `lib/runtime` | The program around a plugin: commands, workspaces, and `adapters` for each agent |
| `lib/daemon`  | Background work, and the shared daemon                                           |
| `lib/server`  | A plugin on another machine: the server, and the client that asks it             |
| `lib/lua`     | Running Lua                                                                      |
| `lib/plugins` | What only some plugins need. `screen` draws a plugin's `view`                    |
| `plugins`     | Sourcefed, Chauffeur, Files and Todos                                            |

Each has its suites in `tests`.

## Test

```bash
./build.sh out
./test.sh out                     # all but `live` and `owner`, six at a time
./test.sh out checks deliver      # only these
```

| Suite        | What it covers                                                           |
| ------------ | ------------------------------------------------------------------------ |
| `checks`     | Tools, and attempts to leave the workspace                               |
| `traces`     | What is recorded, what `logs` shows, and that tokens stay hidden         |
| `author`     | `tack new`, `build` and `release`, and plugins that must not compile     |
| `rules`      | Chauffeur's rules                                                        |
| `sources`    | Sourcefed's sources, against recorded answers                            |
| `watch`      | Sources in the daemon, webhooks and hostile sources                      |
| `live`       | Sourcefed's sources against sites that change and fail. Needs Bun        |
| `background` | The daemon: races, kills and newer versions                              |
| `deliver`    | What becomes of events. Its part `agent` needs OpenCode                  |
| `server`     | A plugin on another machine, and broken connections to it                |
| `upgrade`    | Upgrading and going back                                                 |
| `agents`     | The real Claude Code, OpenCode, Codex and Pi, which have to be installed |
| `screens`    | A plugin's screen in a terminal. Needs tmux                              |
| `panels`     | The same inside the real OpenCode, Claude Code and Pi. Needs tmux        |
| `places`     | Folders on other machines, with `--on` and `--as`                        |
| `owner`      | Another user's files. Needs root, so run it in a Linux container         |

`live` is run in its own way. [emulate](https://github.com/vercel-labs/emulate) plays GitHub and Slack, and [Tear](https://github.com/anomalyco/tear) picks what
happens there and which request fails. A failure comes with a command that repeats it:

```bash
cd plugins/sourcefed/tests/live
bun install
bun run test
```

The suites use scratch folders and stand-ins for models and sites, so they need no accounts. Nothing runs them for you on GitHub, so run
those your change touches before you merge, and `agents`, `panels` and `deliver` when you change something an agent sees. After changing the commit hook, run `bash .github/scripts/test-pre-commit.sh`. In Docker, Codex needs `--security-opt seccomp=unconfined`,
and `deliver` needs `--init`, or programs that ended pile up and slow it down.

Moving to a newer Blood means changing its version in `workspace.blood` and `cli/build.blood`.
