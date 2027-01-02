# Writing a plugin

A plugin is a folder of Blood files. Its name is the folder's name: small letters, digits and `_`.

| Command         | What it does                                                |
| --------------- | ----------------------------------------------------------- |
| `tack new NAME` | Makes a folder with a working plugin                        |
| `tack build`    | Makes the program, in the plugin's `build` folder           |
| `tack release`  | Makes it for macOS and Linux, ready to publish. Needs a Mac |

You write no package files and no list of tools. The names of the files say what is in them, and `tack build` fetches the right compiler.

## The folder

| File                      | What is in it                                                                                |
| ------------------------- | -------------------------------------------------------------------------------------------- |
| `manifest.json`           | What the plugin is for, its [scripts](#scripts), and what it may ask the [agent](#the-agent) |
| `rules.tool.blood`        | The tool `rules`                                                                             |
| `review.command.blood`    | The command `review`                                                                         |
| `before.hook.blood`       | The hook `on_before`                                                                         |
| `no_rm.before.hook.blood` | One of [several hooks](#several-hooks-of-one-kind) of a kind, as `no_rm`                     |
| `more.blood`              | Any other code, which all files can use                                                      |

- **Folders are yours to choose.** All files see each other's code, in whatever folder they are. `build` and `tests` are left out.
- **No file needs a `namespace`,** since `tack build` adds `namespace PLUGIN` in front of the first line. Write a comment about the whole file with `//`, because Blood takes `///` for the comment of what follows it.
- **A file that does not hold what its name says is refused,** and so is a tool, command or hook in any other file.
- **`about` in the manifest is what people and agents read:** `{ "about": "Keeps notes." }`. A field that Tack does not know is refused.
- **Editors complete and check the manifest** when it has `"$schema": "build/manifest.schema.json"`, as one from `tack new` does. `tack build`
  writes that file, also when it refuses the manifest, so after cloning a plugin, build it once.

## Tools

A tool is a function with a comment and `@derive(tack.ReadTool)` or `@derive(tack.WriteTool)`. This one is in `write_file.tool.blood`:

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

| Service          | What it gives                                                                                   |
| ---------------- | ----------------------------------------------------------------------------------------------- |
| `tack.Workspace` | The files of the project: read, write and list. Paths cannot leave it, and symlinks are refused |
| `tack.Outside`   | Sites and programs that the person listed in `~/.tack/access/PLUGIN.json`                       |
| `tack.Model`     | A yes-or-no answer from a model                                                                 |
| `tack.Shared`    | Small values that all programs of the plugin share                                              |
| `tack.Clock`     | The time, and cron lines                                                                        |
| `tack.Plugin`    | The plugin's name, the folder and the agent's session                                           |
| `tack.Agent`     | The agent's sessions, models, tools and skills, as [the manifest allows](#the-agent)            |

Three parts of Tack are optional: the two in this table, and [`screen`](#a-screen). Using one in your code is enough: `tack build` then puts it
in your program, and leaves it out of others.

| Service           | What it gives                                                            |
| ----------------- | ------------------------------------------------------------------------ |
| `daemon.Works`    | Starting, stopping and listing background work, and asking other plugins |
| `daemon.Job`      | For background work itself: receive, save and sleep                      |
| `daemon.Web`      | For background work: answers webhooks                                    |
| `runtime.Scripts` | Scripts from the project, the person and the plugin                      |

Functions that need the same services can share one name for them. It gives a plugin nothing that the list does not:

```blood
bundle Rules = { tack.Model, tack.Shared, runtime.Scripts }

fn ask(text: str) -> bool needs { Rules } fails { tack.Refused } { ... }
```

The comments in [`lib/sdk`](../lib/sdk), [`lib/plugins/daemon`](../lib/plugins/daemon) and [`lib/plugins/runtime`](../lib/plugins/runtime) describe each one in full.

## The agent

A plugin whose manifest has `"agent": ["read"]` can ask OpenCode or Pi about itself while one of its hooks or tools runs. This one is in
`prompt.hook.blood`, and says when a conversation has filled most of what its model takes:

```blood
pub fn on_prompt(seen: tack.Hook) -> tack.Verdict needs { tack.Agent } fails { tack.Refused } {
    if !tack.Agent.can().contains("session") { return .{} }

    let now = tack.Agent.session(seen.session)?
    let model = tack.Agent.models()?.find({ m => m.provider == now.provider && m.id == now.model })
    let fits = match model { .Some(m) => m.context, .None => 0 }

    if fits == 0 || now.tokens.input + now.tokens.cache_read < fits * 8 / 10 { return .{} }

    .{ tell: "Most of the context is used. Finish this, then suggest a new session." }
}
```

| Function              | What it gives                                                                                                            |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `can()`               | The names of the functions that work here, and none where nothing can be asked                                           |
| `session(id)`         | Its parent, folder, title, provider and model, the tokens of the last reply, and `mark`, which changes with each message |
| `models()`            | Each model the person can use: provider, ID, how many tokens fit, and its prices                                         |
| `messages(id)`        | What was said since the last compaction, with the calls of tools but not their results                                   |
| `tools()`, `skills()` | Names and descriptions; for a skill also its path and text                                                               |

- **`read` lets a plugin see the whole conversation,** so `install` prints it. Without it, every function but `can` fails with `not_allowed`.
- **Claude Code and Codex answer nothing yet.** There, in background work and in `on_tools` and `on_models`, each function fails with
  `unsupported`. A session that the agent does not have is `agent_gone`; Pi only has the one that is open.
- **The time a question takes counts for the hook,** which has 60 seconds in all.

## Hooks

A hook hears what an agent does. Each is one function, such as this one in `idle.hook.blood`:

```blood
pub fn on_idle(seen: tack.Hook) -> tack.Verdict {
    .{ tell: "Run the tests before you stop." }
}
```

`.{ }` is short for `tack.Verdict { }` where the compiler knows that one is wanted. Empty, it lets everything go on.

| Function      | When                               | What it can do                                                                         | Missing in                              |
| ------------- | ---------------------------------- | -------------------------------------------------------------------------------------- | --------------------------------------- |
| `on_before`   | A tool is about to run             | Refuse it, skip the approval prompt, change its input, tell the agent, or end the turn |                                         |
| `on_after`    | A tool has run                     | Tell the agent something, or change the result                                         |                                         |
| `on_prompt`   | A person sent something            | Keep it from the agent, rewrite it, or add hidden context                              |                                         |
| `on_message`  | The agent wrote something          | Listen, or replace the finished reply                                                  | Claude Code, Codex, OpenCode            |
| `on_idle`     | The agent is done                  | Give it another turn, several in a row, and hear when a subagent finishes              |                                         |
| `on_ask`      | The agent wants permission         | Say no, allow, or change the request in the person's place                             | Pi                                      |
| `on_tools`    | The agent makes its list of tools  | Change the list, including descriptions, or switch tools on and off                    | Claude Code, Codex                      |
| `on_models`   | The agent makes its list of models | Change the list or limits, or switch model; in Claude Code only block a switch         | Codex                                   |
| `on_start`    | A session starts                   | Add context at the start, or name the session where the agent allows it                |                                         |
| `on_end`      | A session ends                     | Listen only                                                                            |                                         |
| `on_context`  | Before each model call             | Add context for that call                                                              |                                         |
| `on_compact`  | Before and after compaction        | Cancel it, give instructions for the summary, or replace the summary                   |                                         |
| `on_error`    | A model call failed                | Retry, wait, or switch model                                                           |                                         |
| `on_subagent` | A subagent starts or finishes      | Give it context when it starts, or hear what it returned                               | Pi                                      |
| `on_shell`    | A shell is about to run            | Change its command, folder, environment or time limit                                  | Claude Code, Codex; Pi sees `!cmd` only |

- **An agent starts the plugin only for the hooks it has.** `install` says which of them the agent lacks.
- **One that can fail says `fails { tack.Refused }`,** as tools and commands do. Without it, `fail` or `?` does not build.
- **When `on_before` fails, the call is refused** and the agent gets the reason, also when the hook crashes or takes too long.
- **When any other hook fails, the agent goes on** and the reason is shown or logged.
- **A plugin that is removed, or whose program is gone, refuses nothing,** also in a session that was open before.
- **A refusal wins over an `allow` from another plugin.** Changes are applied in turn.
- **`on_idle` may give several turns in a row.** `turns` counts them since a person last spoke, and Tack stops after 20 in a row.
- **`on_after` can give plain text as the new result.** Claude Code takes it for completed tools, not for failed ones. Codex gives the
  model the change as feedback from the result instead of replacing it. Pi keeps `structuredContent` only when the change gives one.
  Claude Code also needs the tool's own form for its own tools, other than the shell and reading a file.
- **Codex does not start `on_after` when a plugin's tool fails,** only when its own shell command does.
- **`on_start` names the session where the agent allows it.** Codex adds the context but cannot name a session.
- **`on_context` adds its text before each model call in OpenCode and Pi.** Claude Code and Codex add it only at session start
  and with each prompt, and the plugin's log says that it did less there.
- **`on_compact` runs before and after compaction.** Before, `seen.result` is null and `refuse` cancels it, `tell` gives
  instructions for the summary, and `change` (a string) is a summary to use instead. After, `seen.text` is the summary, empty in Codex.
- **`on_error` runs when a model call fails,** with the error in `seen.result`. `allow` retries it, and `change` takes `wait`
  seconds before the retry and a `model` to switch to, as `provider/id`, each optional. In OpenCode and Pi `seen.input` has the
  `provider` and `id` of the model that failed, and `attempt`, which is 1 the first time.
- **A switch of model stays** until something changes it back, and may go to another provider. A model that the person chose
  meanwhile wins. In OpenCode a model that already failed in the same call is not taken again.
- **In OpenCode, `on_subagent` hears the `subagent` tool before the child starts.** `seen.input` is the tool input
  (`agent`, `description`, `prompt`), `seen.helper` is the agent ID, and `tell` is appended to `prompt` after a blank line, so
  the child has it on its first model call. When the child goes idle, `on_subagent` runs again with its last text in
  `seen.result` and the same `helper`; a child that goes idle again is heard again. A child not started by the tool is still
  heard through its child session, with its session ID as `helper` when its agent is unknown. Claude Code and Codex give
  `agent_id` as `helper`.
- **A hook has 60 seconds;** in OpenCode `on_tools` and `on_models` have 10, since OpenCode holds up everything while they run. Then
  the agent goes on without it, or refuses the call in `on_before`. Codex gives `on_before` 55.
- **A plugin's tool has a name of its own in each agent,** such as `mcp__files__write_file` in Codex and `files_write_file` in Pi. Look at how
  `tool` ends.

### What a tool call does

Agents name the fields of their tools differently, and a misspelt name in `seen.input` only finds nothing. These give the common
calls typed, so a misspelt field does not build:

| Function         | What it gives                                                                            |
| ---------------- | ---------------------------------------------------------------------------------------- |
| `seen.shell()`   | `command` and `folder`, or none for another tool                                         |
| `seen.read()`    | `path`, `offset` and `limit`, or none for another tool                                   |
| `seen.changes()` | Each file that a write, an edit or a patch changes: its `path`, and `what` becomes of it |

```blood
pub fn on_before(seen: tack.Hook) -> tack.Verdict fails { tack.Refused } {
    if seen.shell()? is .Some(call) && call.command.contains("rm -rf") {
        return .{ refuse: "Delete files one at a time." }
    }

    for change in seen.changes()? {
        if change.path.ends_with(".env") { return .{ refuse: "Leave .env alone." } }
    }

    .{}
}
```

For any other tool, such as an MCP server's, `input_as` gives the input as a type of your own:

```blood
@derive(std.Json)
struct Issue { title: str, body: Option<str> }

if seen.tool.ends_with("create_issue") {
    let issue: Issue = seen.input_as()?
    if issue.title.is_empty() { return .{ refuse: "Give the issue a title." } }
}
```

- **`input_as` fails when a field is missing or of another kind.** One with a default or an `Option` may be missing, so a misspelt name there only finds nothing.
- **`seen.input.field("labels")` is one field as it came,** or `.Null` when there is none, as is `field` of any other JSON.
- **They fail when such a call cannot be read,** as when an agent renames a field. In `on_before` the call is then refused.
- **Paths are as the agent wrote them,** so some are relative to `seen.folder`.
- **They are for `on_before` and `on_after`.** In OpenCode, `on_ask` has the permission as its input, not the call.

### Several hooks of one kind

Put each in a file `NAME.WHEN.hook.blood`, as the function `NAME`. They run in the order of their paths, so `10_first/` comes before `20_then/`:

- **Each sees what the ones before it changed.**
- **The first that refuses or stops is the last that runs.** In `on_before`, so is one that fails.
- **One that fails in any other hook is reported,** and the next has its turn.

## Commands

A command is a function with a comment and `@derive(tack.Command)`. It takes no arguments and returns the prompt text the agent runs. This one is in
`review.command.blood`:

```blood
/// Review the current changes
@derive(tack.Command)
pub fn review() -> str {
    "Review the current changes for bugs and missing tests."
}
```

- **The comment is what the agent shows in its slash menu,** as `/PLUGIN:COMMAND`, such as `/notes:review`.
- **What a person types after the command follows its prompt,** separated by a blank line. The command function does not take those
  words as Blood arguments.
- **Compiled, it works in OpenCode, Pi and Claude Code.** Claude Code gets a `commands/COMMAND.md` file at install; Codex does not
  have plugin commands that run a function.
- **`PLUGIN command COMMAND` prints the prompt text,** without starting an agent.

### Named hooks

Every hook has a name: the ones above are `agent.before`, `agent.after`, `agent.prompt`, `agent.message`, `agent.idle`,
`agent.ask`, `agent.tools`, `agent.models`, `agent.start`, `agent.end`, `agent.context`, `agent.compact`, `agent.error`,
`agent.subagent` and `agent.shell`, and a plugin can call one of its own, such as Sourcefed's `sourcefed.event`.

A plugin declares a named hook by calling `tack.Outside.hook`:

```blood
pub fn deliver(event: daemon.Event) -> daemon.Outcome needs { tack.Outside } fails { tack.Refused } {
    let said = tack.Outside.hook("sourcefed.event", tack.Hook {
        folder: event.folder.clone(),
        input: event.data.clone(),
    })
    if !said.refuse.is_empty() { return .Drop { why: said.refuse } }
    .Send { text: "event", quiet: false, why: said.problem }
}
```

- **A plugin answers any named hook with `answer`:** `pub fn answer(name: str, seen: tack.Hook) -> tack.Verdict` returns a
  refusal, something to tell, a change, or a problem, like an `on_*` function does.
- **A plugin hears other extensions' events when it lists them in `hears`:** `pub fn hears() -> Vec<str>` returns names
  such as `pi.events:NAME` or `opencode.rpc:ID.EVENT`, which `answer` then receives.
- **Other extensions' events are named hooks.** In Pi, `pi.events` sends `pi.events:NAME` with the event's data as
  `seen.input`, and a `change` is put into the sender's object before it reads it back. In OpenCode, RPC events
  (`rpc.ID.EVENT`) are `opencode.rpc:ID.EVENT`, listened to only. Since Pi cannot listen to every name, only those in
  `hears`, the person's files and a project's files are heard, read when a session starts and before each turn.
- **The strictest answer wins.** A refusal beats an allow, every `tell` is kept, and since each answer sees the hook as it came, the last `change` counts. A plugin
  that answers with something other than a verdict is reported in `problem`.
- **Your own files answer them too.** Put a file named after the hook in `~/.config/tack/hooks/` or in
  `.tack/hooks/` from the project folder up to its repository's root:
  - `agent.before.lua` defines `function answer(ctx, seen)` and returns a table such as `{ refuse = "no" }`. `agent.before.js` and
    `agent.before.py` do the same in JavaScript and Python, in a plugin whose manifest names them.
  - `agent.before.json` is a list of `{ "when": {...}, "then": {...} }` rules. `when` can have `tool` (its exact name),
    `input` or `text` (a substring of the call's input, result or text) and `pattern` (a case-insensitive regular expression
    over the same). `then` has one or more of `refuse`, `tell` and `allow`, each with its reason.
- **A file takes effect at once.** A broken one is ignored and reported in `tack logs`. A project can add answers, but its file
  with the same name as one of yours does not replace yours.
- **Every answer from a file is in `tack logs`,** like an answer from a plugin.

## A screen

A plugin with a `view` function has a screen. You say what is on it, and Tack draws it: in a terminal when a person runs `PLUGIN` alone, and
in the agent as `/PLUGIN`. This is the one of `todos`, shortened:

```blood
pub fn view() -> screen.Ui needs { tack.Workspace } fails { tack.Refused } {
    let rows = load()?.map({ text => screen.Ui"""
    <Row id="$text" text="$text">
        <Key press="f" title="finish" tool="finish_todo" text="$text"/>
    </Row>
    """ })

    screen.Ui"<List title='Todos' empty='Nothing to do'>$rows</List>"
}
```

| Piece                     | What it is                                                                                     |
| ------------------------- | ---------------------------------------------------------------------------------------------- |
| `List`                    | The whole screen: a `title`, and what to say when it is `empty`                                |
| `Section`                 | A part of a list, with a `title` and a `note`                                                  |
| `Row`                     | One line: `id`, `text`, and if you like an `icon`, a `note` and a `tone` (`error` or `muted`)  |
| `Detail`                  | A `name` and a `value`, shown while its row is chosen                                          |
| `Key`                     | A key to `press` that runs one of your tools. Its other attributes are the tool's arguments    |
| `Files`, `Tree`, `Editor` | The other kind of screen: files beside a box to change one in. See [`files`](../plugins/files) |

- **A key runs a tool, and then `view` is asked again.** It is also asked when a file that it read changes: the operating
  system wakes `view --follow` on a file or folder change, so there is no timer for local files. A folder on another
  machine is asked again every 2 seconds. You keep no state.
- **In OpenCode and Pi the screen knows the agent's session,** as `tack.Plugin.session()`, and `view` is asked again when the person
  goes to another one. It is empty elsewhere, and on OpenCode's home screen. A tool that a key runs has no session of its own, so
  give it as an attribute of the `Key`.
- **`confirm` on a `Key` asks the person first.**
- **What you put in with `$` stays text,** whatever is written in it.
- **Nobody's text is lost.** Saving a file that has changed meanwhile is refused, and unsaved text is still there when the screen is opened again. In a
  terminal, where leaving ends the program, it takes a second press to leave without saving.

| Where       | What a person sees                                                                     |
| ----------- | -------------------------------------------------------------------------------------- |
| A terminal  | The screen, by key and by mouse                                                        |
| OpenCode    | What is not `muted` in the sidebar, and `/PLUGIN`. Each tab shows its own folder       |
| Claude Code | `/PLUGIN` opens a pane                                                                 |
| Pi          | What is not `muted` in a line above the prompt, with each `error` first, and `/PLUGIN` |
| Codex       | Nothing, since a plugin cannot draw there                                              |

`PLUGIN view` prints the screen as JSON, and `view --follow` prints it again on each change. An agent adds its
session, as in `view --follow opencode:ID`. It watches standard input and the
files the last view read, waking on their changes instead of asking again on a timer.

## Background work

A plugin with a `work` function can go on when nobody calls it. `daemon.Works.start` starts a piece of work, and the shared daemon runs the
plugin's program for it until it is stopped.

- **Events and state are saved together,** with `daemon.Job.save`, or neither is. A program can die at any time and goes on from the last save.
- **`deliver` decides what becomes of each saved event:** a message for the agent's session, or nothing.
- **`answer` lets other plugins ask yours.** Sourcefed calls the named hook `sourcefed.event` about each event.
- **`webhook` answers requests** that come in through `daemon.Web`.

[Sourcefed](https://github.com/wrkhse/sourcefed/tree/blood) uses all of these.

## Scripts

`manifest.json` says which folders of your plugin have scripts, and in which languages:

```json
{
  "$schema": "build/manifest.schema.json",
  "about": "Keeps a project tidy.",
  "scripts": { "rules": ["lua", "js"] }
}
```

Your code then has each folder as `scripts.FOLDER`, a `runtime.Folder`, which finds them:

```blood
for rule in scripts.rules.all(folder)? { ... }
let one = scripts.rules.nearest("tidy", folder)?
```

The languages are `lua`, `js` (JavaScript), `py` (Python) and `json` (rules without code), and the ending says which a file is in.
A folder's name has only letters, digits and `_`, since code uses it.
Only the folders and languages you name are looked in, nearest first:

1. `.PLUGIN/FOLDER` in the folder where the work was started, then in each parent up to the repository's root
2. `~/.config/PLUGIN/FOLDER`
3. The plugin's own, which go into its program. `tack build` says when there is no such folder. A script in a top folder of your plugin that the manifest does not name is refused,
   except in `tests`.

`all` gives every script in a folder, with its `level`: 0 for the plugin's own, 1 for the person's and more for a project's.
`nearest` gives the one with that name, without its ending, in the order of the languages. `SCRIPT.ask` calls one of a
script's functions, and takes helpers to load before it as `libs`. `runtime.run` calls one that goes on and keeps its state.
To choose functions of yours that a script can call, use `runtime.ask` with a layer of `tack.Functions`.

All take any value with `@derive(std.Json)`, or a `std.json.Value`, and the script gets its fields. This hook lets a script refuse a
tool call, with `function tool_before(ctx, seen)` and `seen.input.command` in Lua:

```blood
pub fn on_before(
    seen: tack.Hook,
) -> tack.Verdict needs { std.Log, runtime.Scripts } fails { tack.Refused } {
    let rule = scripts.rules.nearest("tidy", seen.folder)?
    .{ refuse: rule.ask("tool_before", seen)?.said.as_str() ?? "" }
}
```

A value too large or too deep to read back is refused with `invalid_args`, and the script does not run.

**JavaScript and Python run in engines built into the program,** QuickJS-ng and MicroPython, which make it about 3.6 MB larger,
so a plugin has one only when its manifest names `js` or `py`.

- **The engines are made the first time a plugin names one,** into `TACK_ENGINES` or `engines` in Tack's home, and kept there.
  This needs `curl`, `tar`, `unzip`, `make` and `python3`, and takes a few minutes. The tools and sources are fetched and
  checked against the checksums in `lib/plugins/runtime/native/make.sh`, which has them for arm64 macOS and arm64 and x86_64
  Linux. Elsewhere such a plugin is refused, and the rest build as before.
- **Scripts in each language get about as much work as a Lua script,** the same memory, and no files, programs or sites except
  through the plugin's functions. Like Lua, they have no clock: the time is always 0, and the same random numbers come each time.
- **Helpers run before a script only when they are in its language.**

## What every plugin's program can do

| Command                                          | What it does                                          |
| ------------------------------------------------ | ----------------------------------------------------- |
| `install claude\|opencode\|codex\|pi [--remove]` | Adds the plugin to an agent, or takes it away         |
| `upgrade`                                        | Puts this version in place in every agent that has it |
| `rollback`                                       | Goes back to the version before                       |
| `logs [ID]`                                      | Shows what happened lately, or all of one call        |
| `replay [FROM...]`                               | Runs the hooks again, and shows what it says now      |
| `mcp`                                            | Serves the tools to any MCP client                    |
| `client`                                         | Prints a TypeScript module that calls the tools       |

A plugin with background work has `server`, which moves it to a machine that stays on.

`install` keeps the program in `~/.tack/bin`, with the version before it beside it as `NAME.before`. If the version in place cannot run at all,
run `~/.tack/bin/NAME.before rollback`.

**When something went wrong,** `logs` shows each call and hook with its time and result, and `logs ID --full` what went in and came out. You
write nothing for it. `tack logs` does the same for all plugins. The files are in `~/.tack/traces`, for 7 days. Tokens are hidden in what `logs`
shows, but other secrets are not, so look before you share it.

**To see what a change would have done,** `replay` runs the plugin's hooks again on what it heard before, and shows each hook where it
answers otherwise now, with what it said then. It takes days such as `2026-12-31`, the start of trace IDs, a file of traces, or a Claude
Code transcript (`~/.claude/projects/.../SESSION.jsonl`), which has no answers, so what the plugin says to it is shown; with none, the
newest day. `--json` gives each hook replayed, changed or not, and the program exits with 1 when any answer changed. `tack replay` runs
every installed plugin's own `replay`.

A replay changes nothing and writes no trace. The plugin starts with nothing in `tack.Shared`, and keeps what it sets until the replay
ends. `tack.Clock.now` is the time the hook was heard. A question to the model gets the answer recorded for it, and one with none is
refused, unless `--model` is given. `tack.Agent` gives what the agent answered then, except `messages`, of which only the number is
kept. Sites, programs, other plugins and background work are not reached: those are refused, and the
replay says so under the hook. Your own hook files still answer, as they do in the plugin.

**To call the tools from a program,** save what `client` prints, such as `files client > files.ts`, and import it:

```ts
import { Files, Refused } from "./files.ts";

const files = new Files({ cwd: "/home/me/site" }); // also `program`, `on` and `env`
await files.writeFile({ path: "a.txt", content: "hi" }); // "wrote a.txt"
await files.close();
```

- **Each tool is one method,** named in camelCase, with its comment as the doc comment and its arguments typed from its schema. It
  returns the tool's text. There are no other methods: a program can do what an agent can, and no more, so every tool is a method
  and a command, and nothing is only for programs.
- **The calls go through `PLUGIN mcp`,** started once and kept until `close`, so a program gets the same answers, refusals and
  trace as an agent, and many calls start one program. Calls made at once are answered in turn.
- **A refusal is thrown as `Refused`,** with the `code` and `message` an agent gets, such as `fs_denied`. A program that cannot
  be started or ends is `unreachable`.
- **It needs only Node's own modules,** and runs in Node 22.18 or later, Bun and Deno (`deno run -A`). Print it again when the tools change.

**To add a line of your own,** use Blood's `std.Log` in a tool, hook, `answer`, `work` or `deliver`, with `needs { std.Log }`:

```blood
pub fn hello() -> str needs { std.Log } {
    std.Log.warn("hello was called", [.Int("times", 1)])
    "hi"
}
```

`logs ID` shows it under its call as `warn  hello was called times=1`. `print` in a script or hook file, in any language, does the same, as `info`. Such a line
is never sent anywhere. A function that asks or runs a script needs `std.Log` too. In `work` the lines wait with the poll's
other steps: they are written under the event a poll finds, and dropped with the rest when it finds nothing.

**In Codex,** `install` also approves the plugin's own hooks, because Codex skips the others without a word. `/hooks` in Codex shows them.
`codex exec` cannot ask anyone, so a tool that writes has to be allowed in Codex's settings first.

## A workspace on another machine

Every plugin takes `--on`, for one command or for an install. `--as` gives the address a short name, which all your plugins then know:

```bash
files --on me@studio.example.com:/home/me/site --as studio read-text-file README.md
files --on studio read-text-file README.md
files install opencode --on studio       # beside the one for this machine, as files_studio
```

- **The plugin has to be installed on that machine too,** and SSH has to connect without asking for anything.
- **An install for another machine has the tools and the screen,** such as `/files-studio`. Hooks and events belong to the one for this machine.
- **The names are in `~/.tack/places.json`.** Edit it to change or remove one.

`TACK_WORKSPACE` can name another folder, or any command that reaches one: `TACK_WORKSPACE='|ssh server files reach /srv/project'`.

## Publishing

```bash
tack release notes       # on a Mac, with lld from Homebrew
```

- **It makes four archives and their checksums in `notes/build`,** and ends with the `gh` command that would publish them. It publishes nothing itself.
- **Publish `NOTICES.txt` with them,** from the folder Tack is installed in. Your programs hold code of others, whose licences ask for it.
  If the manifest names `js` or `py`, add the licences of QuickJS-ng or MicroPython and of wasi-libc and WABT, which are not in it.
- **A repository can have its own Tack,** of the version it was tested with. This puts one in `.tack-cli` and leaves your own as it is:
  `curl -fsSL https://github.com/wrkhse/tack/releases/download/v0.2.0/install.sh | TACK_VERSION=v0.2.0 TACK_DIR=.tack-cli sh`,
  then `.tack-cli/tack release notes`.
- **The first release fetches 6 MB from Debian's archive,** which Linux programs are linked with. Each file has a fixed checksum.
- **The programs also run on older processors,** such as a Raspberry Pi 4's.
- **All archives are of the same version.** A release that fails while they are put in place leaves no checksums.
- **The folder's path cannot have `#`, `*`, `?`, `[`, `\` or invisible characters in it,** or `gh` could publish other files.
- **Do not run git inside `build`** when others can change the repository. Files there could make git run their code.
