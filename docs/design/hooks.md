# Hooks

What a plugin can hear and change in an agent. The goal: cover everything OpenCode, Pi, Claude Code and Codex let a plugin do. The widest agent sets what a hook can do, and in a more closed agent the same hook does less, or nothing. This is a design; steps 1 to 5 are built.

Checked against OpenCode 2.7.0, Pi 1.12.0, Claude Code 2.1.358 and Codex 0.180.0, from their source or docs, on 31 December 2026.

## What each hook can do

● works fully · ◐ partly · — does nothing there

### The hooks tack has, widened

| Hook         | What is new                                                                                  | OpenCode                                           | Pi                               | Claude Code                             | Codex                 |
| ------------ | -------------------------------------------------------------------------------------------- | -------------------------------------------------- | -------------------------------- | --------------------------------------- | --------------------- |
| `on_before`  | `allow` skips the approval prompt, `tell` adds context, `stop` ends the turn                 | ◐ allow via `on_ask`, no `stop`                    | ◐ no approvals                   | ●                                       | ◐ no `stop`           |
| `on_after`   | `change` also turns an error into a result, and replaces the result instead of adding a note | ●                                                  | ● keeps structured content       | ◐ `updatedToolOutput`, not failed tools | ◐ feedback only       |
| `on_prompt`  | `change` rewrites the text, `tell` adds hidden context                                       | ●                                                  | ●                                | ◐ adds context, can't rewrite           | ◐ same                |
| `on_message` | `change` replaces the finished reply                                                         | —                                                  | ●                                | — screen only                           | —                     |
| `on_idle`    | several turns in a row, up to a limit the plugin sets; also when a subagent finishes         | ● `experimental.idle`                              | ●                                | ● with `SubagentStop`                   | ● with `SubagentStop` |
| `on_ask`     | `allow` and `change`, decided before the person is asked                                     | ◐ allow via `permission.evaluate`, no input change | —                                | ●                                       | ◐ no `change`         |
| `on_tools`   | change descriptions, switch tools on and off                                                 | ●                                                  | ● `setActiveTools`, descriptions | —                                       | —                     |
| `on_models`  | change the list or limits, or switch model                                                   | ●                                                  | ● `setModel`                     | ◐ can block a switch                    | —                     |

### New hooks

| Hook          | What it is for                                                                  | OpenCode                         | Pi                                     | Claude Code                               | Codex                              |
| ------------- | ------------------------------------------------------------------------------- | -------------------------------- | -------------------------------------- | ----------------------------------------- | ---------------------------------- |
| `on_start`    | A session starts: add context, name it                                          | ●                                | ●                                      | ●                                         | ◐ cannot name the session          |
| `on_end`      | A session ends: listen                                                          | ● when deleted                   | ●                                      | ● the end has 1.5 s                       | ● 1 s, max 3                       |
| `on_context`  | Add to the system prompt or the messages before each model call                 | ● `context`, `experimental.step` | ● `before_agent_start`, `context`      | ◐ at session start and with a prompt only | ◐ same                             |
| `on_compact`  | Before and after compaction: cancel it, write the summary, or give instructions | ●                                | ◐ cancels or replaces, no instructions | ◐ cancels or gives instructions           | ◐ stops before, no summary after   |
| `on_error`    | A model call failed: retry, wait, or switch model                               | ● `retry`                        | ◐ listen, then `setModel`              | ◐ listen only (`StopFailure`)             | ◐ listen only (`PostModelRequest`) |
| `on_subagent` | A subagent starts (add context) or finishes                                     | ● via the `subagent` tool        | —                                      | ●                                         | ●                                  |
| `on_shell`    | Change the environment, folder or time limit of a shell                         | ● `shell.create.before`          | ◐ `!cmd` only                          | —                                         | —                                  |
| Commands      | A plugin adds slash commands                                                    | ●                                | ●                                      | ● plugin `commands/`                      | —                                  |

Left out until a plugin needs them: model HTTP traffic (OpenCode `http.*`, Pi `before_provider_request`), titles, phone notifications, worktrees, MCP elicitation, file and config changes.

## Named hooks

Every hook has a name, and anything can declare one:

| Who declares it                | Examples                                            |
| ------------------------------ | --------------------------------------------------- |
| tack, for the agent            | `agent.before`, `agent.ask`, `agent.subagent`       |
| a plugin                       | `sourcefed.event`, `chauffeur.judged`               |
| another extension in the agent | `pi.events:subagent.start`, `opencode.rpc:ID.EVENT` |

A plugin declares one by calling `tack.Outside.hook(name, seen)`; what comes back is a `tack.Verdict`: the strictest answer. Every answer sees the hook as it came, so when several change it the last one counts. A plugin answers any named hook with `pub fn answer(name: str, seen: tack.Hook) -> tack.Verdict`, and an answer that is not `tack.Verdict`-shaped is reported in `problem`. A plugin that wants to hear another extension's event names it in `pub fn hears() -> Vec<str>`. This is `Outside.ask` and `answer` made general: Sourcefed's question about each event is the hook `sourcefed.event`, and Chauffeur answers it the same way it answers `agent.before`.

Agent hooks have the names `agent.before`, `agent.after`, `agent.prompt`, `agent.message`, `agent.idle`, `agent.ask`,
`agent.tools`, `agent.models`, `agent.start`, `agent.end`, `agent.context`, `agent.compact` and `agent.error`.

### Your own files

You can answer any named hook without writing a plugin: put a file named after the hook in

1. `.tack/hooks/` in the project, and
2. `~/.config/tack/hooks/`.

| File                                 | What it is                                                                                                         |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------ |
| `agent.before.lua`                   | `function answer(ctx, seen)`, returning a table shaped like `tack.Verdict`, with the same limits as plugin scripts |
| `agent.before.js`, `agent.before.py` | The same in JavaScript or Python, in a plugin whose manifest names them                                            |
| `agent.before.json`                  | A list of `{ "when": {...}, "then": { "refuse" \| "tell" \| "allow": "..." } }`, for rules that need no code       |

In JSON, `when` can match `tool` exactly, `input` or `text` as a substring of the hook's input, result or text, and `pattern` as a case-insensitive regular expression over the same. `then` takes one or more of `refuse`, `tell` and `allow`, each with its reason.

The same rules as plugin scripts apply: a file takes effect at once, a broken one is ignored and reported in `tack logs`, and every answer from a file shows there like an answer from a plugin. A project can add answers, but its file with the same name as one of yours does not replace yours.

## Other extensions

Each agent lets other plugins add what it lacks. Pi has no permissions or subagents of its own, so extensions add them. Tack sees their work in three ways:

| What the extension does                                                  | What tack can do                                                                                                                                                                               |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Adds a tool, such as a `subagent` tool                                   | Everything: every agent sends every tool call through `on_before` and `on_after`, whoever added the tool                                                                                       |
| Sends events to other extensions (Pi `pi.events`, OpenCode `rpc` events) | Listen in every agent. In Pi, also change the event if the extension reads it back after sending it, because Pi calls listeners at once and tack's Pi connection already decides synchronously |
| Asks before it acts                                                      | Answer it, if the extension sends a request on a channel tack listens to, such as `tack:ask` with the hook's name. Extensions that don't do this can't be stopped, only heard                  |

Pi has no wildcard for `pi.events`, and OpenCode publishes custom events only as RPC events, `rpc.ID.EVENT`. So Tack listens to the names a plugin lists in `hears`, and to the names of the person's and a project's hook files: `pi.events:NAME.lua` or `opencode.rpc:ID.EVENT.lua`. OpenCode's are listened to only; Pi's change goes into the sender's own object.

So a Pi subagent extension shows up in tack as a tool call, and its events can be read by your own `pi.events:NAME.lua`.

## Connection fixes

These fixes are needed whatever else is built:

- **Claude Code lets a tool run when a guard times out.** Install `PreToolUse` with `onFailure: "block"`. Codex lets it run too and has no such
  setting, so the command that starts the hook stops a slow one and refuses.
- **OpenCode `on_ask` answers after the person has been asked.** Move it to `permission.evaluate`.
- **OpenCode `on_idle` runs after the session has stopped.** Move it to `experimental.idle`.
- **Codex waits on hooks that only listen.** Install them as `async`.
- **Neither OpenCode nor Pi stops a slow plugin.** Tack's own limits are the only protection, so each needs a test.
- **Some of the OpenCode hooks are marked experimental.** Their names may change, so a test should catch it.

## What stays in tack from the open issues

The Chauffeur and Sourcefed features themselves are built in their own repositories. Tack keeps only what they need from it:

| Issue | Stays in tack                                                              | Moves                                                  |
| ----- | -------------------------------------------------------------------------- | ------------------------------------------------------ |
| #245  | How a plugin describes a view, and how a view hears that something changed | Sourcefed's sidebar, `/sourcefed`, status line         |
| #246  | `tell` in `on_prompt`, `allow` in `on_ask`, `on_error`                     | Skills, `load_skill`, permission gates, model failover |
| #247  | A way to run a plugin against recorded calls: `replay`, built              | The bench and its tasks                                |
| #249  | Commands, `on_tools` descriptions                                          | The small OpenCode plugins themselves                  |

## Order of work

1. The connection fixes.
2. The new answers in the existing hooks: `allow`, `tell`, `change`, several idle turns.
3. Named hooks, with Sourcefed's event as the first plugin-declared one, and your own Lua and JSON files.
4. The new hooks, one at a time, each with a test in every agent where it does something.
5. Other extensions in Pi and OpenCode.

## Decided

- **A refusal wins.** When one answer allows and another refuses, the call is refused, and the agent hears the refusal's reason.
- **A hook does what it can, and says so.** In Claude Code and Codex, `on_context` adds its text at session start and with each prompt, and the plugin's logs say that it did less there.
- **`tack:ask` waits** until an extension wants to use it.
- **A replay is a command of each plugin's program** (#247), like `logs`, since only the program has the plugin's code. `tack replay` runs each
  installed one, and names one whose program is from before `replay`. The program's `main` gives the plugin other services for it: a clock at the hook's time, `tack.Shared` in memory, the
  model's recorded answers, and `tack.Outside` that reaches nothing but the person's hook files. An optional plugin names the layers a replay
  replaces in its `join.json`, under `replay`: the runtime's hook files write no trace, and background work is not reached.
- **A replay starts with nothing in `tack.Shared`**, not with what the plugin had saved at the time, which no trace keeps. A rule that remembers,
  such as Chauffeur's cooldown on what it told, may then answer otherwise partway through a day: it tells again what it had already told
  before the recording starts. Replaying a whole day from its start gives the fewest such changes.
- **A recording is what `logs` reads, or a Claude Code transcript.** From traces, each hook's start gives what the plugin heard, its end what
  it said, and its `judge` steps what the model answered. A transcript gives each prompt and each tool call before and after it ran, made
  into what Claude Code's hooks would have sent. Only an answer that differs from the recorded one counts as changed, so a transcript shows
  what the plugin says and changes nothing. A call that reaches for something the replay does not give is refused as it would be when that
  fails, so the answer may differ; the replay names what was not reached.
- **Chauffeur's recorded calls are compared with `replay --json`**: `tests/rules.py` writes them as a file of traces and reads back the rules
  that fired.
- **`on_subagent` names the subagent by its agent ID** where the agent gives one: OpenCode's `subagent` tool's `agent`, Claude Code and Codex's `agent_id`. A child session known only by its session ID uses that, as OpenCode's fallback for children not started by the tool.
