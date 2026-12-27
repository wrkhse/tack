# Contributing

## Set up

Install [Blood](https://github.com/anomalyco/blood) and turn on the commit hook, which formats the files you commit:

```bash
git config core.hooksPath .githooks
```

It formats Markdown, JSON, YAML and JavaScript with [tidy](https://github.com/lukeed/tidy). Blood has no formatter yet.

## Where things are

| Folder                                     | What it holds                                                    |
| ------------------------------------------ | ---------------------------------------------------------------- |
| `tack`                                     | What a plugin's author uses                                      |
| `plugin`                                   | The program around a plugin: commands, MCP, hooks and installing |
| `daemon`, `keeper`                         | Background work, and the shared daemon                           |
| `lua_scripts`                              | Running Lua                                                      |
| `main`                                     | The `tack` command                                               |
| `sourcefed`, `chauffeur`, `files`, `todos` | Plugins                                                          |
| `test`                                     | The suites                                                       |

## Test

```bash
./build.sh out
python3 test/checks.py out
```

| Suite        | What it covers                                                           |
| ------------ | ------------------------------------------------------------------------ |
| `checks`     | Tools, the log, and attempts to leave the workspace                      |
| `author`     | `tack new`, `build` and `release`, and plugins that must not compile     |
| `rules`      | Chauffeur's rules                                                        |
| `sources`    | Sourcefed's sources, against recorded answers                            |
| `watch`      | Sources in the daemon, webhooks and hostile sources                      |
| `background` | The daemon: races, kills and newer versions                              |
| `deliver`    | What becomes of events. Its part `agent` needs OpenCode                  |
| `upgrade`    | Upgrading and going back                                                 |
| `agents`     | The real Claude Code, OpenCode, Codex and Pi, which have to be installed |
| `owner`      | Another user's files. Needs root, so run it in a Linux container         |

The suites use scratch folders and stand-ins for models and sites, so they need no accounts. CI runs all of them except those with real agents,
so run `agents` and `deliver` yourself when you change something an agent sees. In Docker, Codex needs `--security-opt seccomp=unconfined`.

Moving to a newer Blood means changing its version in `workspace.blood`, `main/author.blood` and `.github/workflows/check.yml`.
