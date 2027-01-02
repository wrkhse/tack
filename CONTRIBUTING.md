# Contributing

## Set up

Install [Blood](https://github.com/anomalyco/blood) and turn on the commit hook, which formats the files you commit:

```bash
git config core.hooksPath .githooks
```

It formats Markdown, JSON, YAML and JavaScript with [tidy](https://github.com/lukeed/tidy). Blood files are formatted with [Bloodier](https://github.com/onurceri/bloodier), a community project, which needs Node.js.
Then `.github/scripts/lint.py` checks their shape, and the JavaScript they hold: not counting blank lines and comments, a file has at most 400 lines and a function at most 70; a file holds one program in a raw string at most, and a folder at most 8 Blood files. A block, and a run of guards, has a blank line on each side unless it starts or ends a scope; there is no blank line just inside braces, and never two in a row. The `checks` suite runs it on every file.

## Where things are

| Folder                | What it holds                                                                        |
| --------------------- | ------------------------------------------------------------------------------------ |
| `cli`                 | The `tack` command                                                                   |
| `lib/sdk`             | What a plugin's author uses                                                          |
| `lib/core/agents`     | Files and hooks for each agent, installing, and `Extra`, where optional plugins join |
| `lib/modules/logs`    | Records each step, and shows them                                                    |
| `lib/modules/broker`  | Workspaces, sites, programs and models                                               |
| `lib/modules/mcp`     | Serves the tools over MCP                                                            |
| `lib/modules/cli`     | A plugin's own command line                                                          |
| `lib/plugins/daemon`  | Optional: background work, the shared daemon, and a plugin on another machine        |
| `lib/plugins/runtime` | Optional: running scripts, with a package in `languages` for each language           |
| `lib/plugins/screen`  | Optional: draws a plugin's `view`, in a terminal and inside the agents               |
| `plugins`             | Sourcefed, Chauffeur, Files and Todos                                                |

Each package uses only those below it: `cli`, `mcp`, `broker`, `logs`, `core`, `sdk`. Optional plugins can use all of these, but not each other,
and nothing else names them. The `author` suite checks this.

An optional plugin is a folder in `lib/plugins` and joins every program whose code names it. The folder itself has what authors see, `part` has what
may touch the machine, and `join.json` says how to join, as `Join` in `cli/build.blood` describes. A language is a folder in
`lib/plugins/runtime/languages`, named after the ending of its files. `runtime.blood` says what it must have.

Each has its suites in `tests`. Two small plugins in `lib/tests/fixtures` are only for these, and `build.sh` builds them too: `feed` has
background work, a screen and sources, and `gate` has hooks that ask rules, also about the events of `feed`.

## Test

```bash
./build.sh out
./test.sh out                     # all but `live`, `owner` and `install`, eight at a time
./test.sh out checks deliver      # only these
./test.sh out agents:pi           # one agent of the agents suite
```

| Suite        | What it covers                                                           |
| ------------ | ------------------------------------------------------------------------ |
| `checks`     | Tools, and attempts to leave the workspace                               |
| `traces`     | What is recorded, what `logs` shows, and that tokens stay hidden         |
| `author`     | `tack new`, `build` and `release`, and plugins that must not compile     |
| `install`    | A release from `release.sh`, on a machine with nothing of ours           |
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

## Release

On a Mac with `lld`, from a clean checkout of `main`. The version is in `cli/main.blood`:

```bash
./release.sh made                   # publishes nothing
./test.sh made install
gh release create v0.2.0 made/*
```
