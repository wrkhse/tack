# Writing a plugin

A plugin is a folder of Blood files. Its name is the folder's name: small letters, digits and `_`.

| Command         | What it does                                                |
| --------------- | ----------------------------------------------------------- |
| `tack new NAME` | Makes a folder with a working plugin                        |
| `tack build`    | Makes the program, in the plugin's `build` folder           |
| `tack release`  | Makes it for macOS and Linux, ready to publish. Needs a Mac |

You write no package files and no list of tools. `tack build` finds everything, and fetches the right compiler.

## Tools

A tool is a function with a comment and `@derive(tack.ReadTool)` or `@derive(tack.WriteTool)`:

```blood
/// Create a file, or overwrite one
@derive(tack.WriteTool)
pub fn write_file(path: str, content: str) -> str needs { tack.Workspace } fails { tack.Refused } {
    tack.Workspace.write(path, content)?
    "wrote $path"
}
```

- The comment is what agents read. The parameters become the checked arguments.
- `WriteTool` says that it changes something, and some agents ask a person first.
- The same function is a command: `files write-file --path a.txt --content hi`.

## What a plugin can reach

A function names what it uses after `needs`. There is nothing else to use: code that reaches past these does not compile.

| Service          | What it gives                                                             |
| ---------------- | ------------------------------------------------------------------------- |
| `tack.Workspace` | The files of the project. Paths cannot leave it, and symlinks are refused |
| `tack.Outside`   | Sites and programs that the person listed in `~/.tack/access/PLUGIN.json` |
| `tack.Model`     | A yes-or-no answer from a model                                           |
| `tack.Shared`    | Small values that all programs of the plugin share                        |
| `tack.Clock`     | The time, and cron lines                                                  |
| `tack.Plugin`    | The plugin's name, the folder and the agent's session                     |

Two parts of Tack are optional. Using one in your code is enough: `tack build` then puts it in your program, and leaves it out of others.
Use in a `test` block alone does not add it, and the build then says `unbound_name`.

| Service           | What it gives                                                            |
| ----------------- | ------------------------------------------------------------------------ |
| `daemon.Works`    | Starting, stopping and listing background work, and asking other plugins |
| `daemon.Job`      | For background work itself: receive, save and sleep                      |
| `daemon.Web`      | For background work: answers webhooks                                    |
| `runtime.Scripts` | Scripts from the project, the person and the plugin                      |

The comments in [`lib/sdk`](../lib/sdk), [`lib/plugins/daemon`](../lib/plugins/daemon) and [`lib/plugins/runtime`](../lib/plugins/runtime) describe each one in full.

## Hooks

A hook hears what an agent does. Each is one function:

```blood
pub fn on_idle(seen: tack.Hook) -> tack.Verdict { tack.Verdict { tell: "Run the tests before you stop." } }
```

| Function     | When                               | What it can do                                           | Missing in             |
| ------------ | ---------------------------------- | -------------------------------------------------------- | ---------------------- |
| `on_before`  | A tool is about to run             | Refuse it, or change its input                           |                        |
| `on_after`   | A tool has run                     | Tell the agent something, or change the result           |                        |
| `on_prompt`  | A person sent something            | Keep it from the agent                                   |                        |
| `on_message` | The agent wrote something          | Only listen                                              |                        |
| `on_idle`    | The agent is done                  | Give it another turn, once for each thing a person sends |                        |
| `on_ask`     | The agent wants permission         | Say no in the person's place                             | Pi                     |
| `on_tools`   | The agent makes its list of tools  | Change the list                                          | Claude Code, Codex, Pi |
| `on_models`  | The agent makes its list of models | Change the list                                          | Claude Code, Codex, Pi |

- **An agent starts the plugin only for the hooks it has.** `install` says which of them the agent lacks.
- **When a hook fails, the agent goes on** and the reason is shown or logged. A plugin that has to refuse then does so itself.
- **`on_after` can give plain text as the new result.** Claude Code and OpenCode do not take a new result for a failed tool. Claude Code
  also needs the tool's own form for its own tools, other than the shell and reading a file.
- **Codex does not start `on_after` when a plugin's tool fails,** only when its own shell command does.
- **A hook has 60 seconds,** and `on_tools` and `on_models` have 10. Then the agent goes on without it.
- **A plugin's tool has a name of its own in each agent,** such as `mcp__files__write_file` in Codex and `files_write_file` in Pi. Look at how
  `tool` ends.

## Background work

A plugin with a `work` function can go on when nobody calls it. `daemon.Works.start` starts a piece of work, and the shared daemon runs the
plugin's program for it until it is stopped.

- **Events and state are saved together,** with `daemon.Job.save`, or neither is. A program can die at any time and goes on from the last save.
- **`deliver` decides what becomes of each saved event:** a message for the agent's session, or nothing.
- **`answer` lets other plugins ask yours.** Sourcefed asks every plugin that has it about each event.
- **`webhook` answers requests** that come in through `daemon.Web`.

[Sourcefed](../plugins/sourcefed) uses all of these.

## Scripts

Lua files in your plugin's folders go into its program, except those in `tests`. `runtime.Scripts` finds them by name, without the `.lua`,
and the nearest first:

1. `.PLUGIN/` in the folder where the work was started, then in each parent up to the repository's root. The person has to run
   `PLUGIN trust` there first.
2. `~/.config/PLUGIN/`
3. The plugin's own.

`runtime.ask` calls one of a script's functions, and `runtime.run` one that goes on and keeps its state. You choose which functions a script
can call, with a layer of `tack.Functions`. A plugin that uses the runtime needs at least one script of its own.

## What every plugin's program can do

| Command                                          | What it does                                          |
| ------------------------------------------------ | ----------------------------------------------------- |
| `install claude\|opencode\|codex\|pi [--remove]` | Adds the plugin to an agent, or takes it away         |
| `upgrade`                                        | Puts this version in place in every agent that has it |
| `rollback`                                       | Goes back to the version before                       |
| `logs [ID]`                                      | Shows what happened lately, or all of one call        |
| `mcp`                                            | Serves the tools to any MCP client                    |

A plugin with scripts also has `trust [--remove]`, which lets this project's own scripts count, for every plugin. One with background work has
`server`, which moves it to a machine that stays on.

`install` keeps the program in `~/.tack/bin`, with the version before it beside it as `NAME.before`. If the version in place cannot run at all,
run `~/.tack/bin/NAME.before rollback`.

**When something went wrong,** `logs` shows each call and hook with its time and result, and `logs ID --full` what went in and came out. You
write nothing for it. `tack logs` does the same for all plugins. The files are in `~/.tack/traces`, for 7 days. Tokens are hidden in what `logs`
shows, but other secrets are not, so look before you share it.

**In Codex,** `install` also approves the plugin's own hooks, because Codex skips the others without a word. `/hooks` in Codex shows them.
`codex exec` cannot ask anyone, so a tool that writes has to be allowed in Codex's settings first.

## A workspace on another machine

`TACK_WORKSPACE` can name another folder, or a command that reaches one. The plugin has to be on that machine too:

```bash
TACK_WORKSPACE='|ssh server files reach /srv/project' files read-text-file --path README.md
```

## Publishing

```bash
tack release notes       # on a Mac, with lld from Homebrew
```

- **It makes four archives and their checksums in `notes/build`,** and ends with the `gh` command that would publish them. It publishes nothing itself.
- **The first release fetches 6 MB from Debian's archive,** which Linux programs are linked with. Each file has a fixed checksum.
- **The programs also run on older processors,** such as a Raspberry Pi 4's.
- **All archives are of the same version.** A release that fails while they are put in place leaves no checksums.
- **The folder's path cannot have `#`, `*`, `?`, `[`, `\` or invisible characters in it,** or `gh` could publish other files.
- **Do not run git inside `build`** when others can change the repository. Files there could make git run their code.
