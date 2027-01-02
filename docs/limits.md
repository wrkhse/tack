# Known limits

- `opencode run --standalone` ends the programs a plugin still has running, so an `on_message` or `on_idle` that takes longer than a few
  milliseconds can be cut off there.
- `on_message` in Claude Code and Codex hears only the last text of a turn, not what came before a tool call.
- `on_tools` and `on_models` hold up all of OpenCode while they run, up to 10 seconds each time, and they run several times. They have to
  be quick. `on_tools` does not see the tools of plugins that load later.
- A plugin that a person removes in Codex itself leaves its approvals in Codex's settings, also after `--remove`.
- A tool's full name can be longer than a model provider takes; nothing checks that.
- When `on_prompt` refuses in OpenCode, the person only sees that sending failed. The reason is in OpenCode's log, since OpenCode gives
  a plugin no way to say it. `codex exec` also says only that it was blocked.
- `on_models` cannot change or remove a model that a person's own OpenCode settings describe. Those settings win.
- `on_before` `stop` does nothing in OpenCode and Codex 0.180: OpenCode's tool hook has no stop, and Codex rejects `continue:false` on
  `PreToolUse`. Pi and Claude Code end the turn.
- OpenCode's `on_ask` `change` changes only the permission's resources and metadata, not the tool's input; use `on_before` `change` to
  rewrite input there. Codex 0.180 rejects `updatedInput` on `PermissionRequest`, so `on_ask` `change` does nothing there.
- Codex 0.180 rejects `updatedMCPToolOutput`. An `on_after` `change` reaches the model as feedback from a blocked result, and the
  original result stays.
- Claude Code does not take a new result for a failed tool from `on_after`; only `tell` reaches the model.
- Claude Code caps its own consecutive Stop-hook continuations below Tack's 20; `CLAUDE_CODE_STOP_HOOK_BLOCK_CAP` raises it.
- Pi has no permissions, so `on_ask` does not run and `on_before` `allow` does nothing.
- Codex cannot name a session from `on_start`. OpenCode has no session-start event before the first prompt, so `on_start` runs with
  the first prompt there.
- Claude Code gives `on_end` about 1.5 seconds. Codex's `SessionEnd` has 1 second by default and at most 3. OpenCode has no
  session end event, so `on_end` runs when its session is deleted.
- `on_context` adds its text before every model call only in OpenCode and Pi. In Claude Code and Codex it adds it at session start
  and with each prompt, and the plugin's logs say that it did less.
- `on_compact`: Claude Code can cancel or give instructions for the summary, but cannot replace it, and cuts instructions at
  10,000 characters. Codex can stop before compacting, but cannot give instructions or replace the summary, and `PostCompact`
  has no summary text. Pi can cancel or replace the summary, but takes no instructions for it. OpenCode cancels by making the
  hook fail, so the compaction shows as failed.
- `on_error`: Claude Code (`StopFailure`) and Codex (`PostModelRequest`) only listen; Claude Code ignores hook output there,
  and Codex reports every model request, of which only failed ones are passed. Pi can switch the model for Pi's next request
  or retry, when Pi's own retry is on, but cannot retry or wait itself. Pi does not retry every error: after a 401 the turn
  ends, and the next prompt goes to the new model.
- Pi has no subagents of its own, so `on_subagent` does not run there.
- In OpenCode, `on_subagent` hears the `subagent` tool's start before the child exists, and puts `tell` in its prompt; a
  child session started any other way is heard only after it exists, and its `tell` is put in its session instructions.
  OpenCode gives `helper` as the agent ID for the tool's children, or the child's session ID when its agent is unknown.
- `tack.Agent` works in hooks and tools in OpenCode and Pi, for a project on this machine. Claude Code and Codex answer nothing, and nor does any
  agent in `on_tools`, `on_models` or background work. In Pi it knows only the session that is open.
- A plugin with `"agent": ["read"]` can read the whole conversation of a session, and pass it on wherever the plugin may reach. `install`
  says so, and nothing asks again.
- The log of a plugin keeps what the agent answered, with the texts of skills but not of messages. An answer over 64 KB, such as a long list
  of models, is cut there, so a replay refuses it.
- `seen.read()` and `seen.changes()` know only the agents' own file tools. A shell command that reads or writes files is only in
  `seen.shell()`, which is how Codex reads, and a plugin's or MCP server's file tool is in none of them.
- `on_shell` in Pi sees only the person's `!command`, not tools or commands the model runs; Claude Code and Codex do not have it.
- `on_models` in Pi can only choose a model it has credentials for, or change its limits; it cannot add one. Claude Code's
  `PreModelSwitch` does not run for automatic fallback or for restoring a model when a session resumes.
- `on_tools` in Pi changes descriptions only in what the model is sent, not in Pi's own screen; it cannot add a tool.
- Codex has no plugin commands: plugin `commands/` files are only migrated to static skills there, so `@derive(tack.Command)` does
  nothing in Codex.
- A Claude Code plugin command gets its prompt through one shell command, pre-approved in the command's `allowed-tools`; a Bash
  deny rule stops it.
- Released programs are not signed by Apple. One downloaded in a browser is stopped by macOS; one fetched with `curl` or `gh` runs. They
  need macOS 15 or later.
- `tack release` is for plugins. `tack` itself is released with `release.sh` in this repository. Both need a Mac.
- `tack build` leaves the archives of an earlier release where they are, so run `tack release` again before publishing.
- An event is kept once for each id. A source has to give the same thing the same id each time.
- A line that makes a script fail stays first in the queue, and the error is shown. Dropping it silently would lose an event.
- One message holds at most 4 MB. Events keep their ids forever.
- A script that is a symlink is followed, since people link their own settings. So is one in a project.
- A hook file that is a symlink is followed too, and a project's hook file with the same name as one of the person's is ignored.
- Pi's `pi.events` has no wildcard. Tack hears only event names a plugin lists in `hears` or a person's or project's hook file names, read when a session starts and before each turn; events under other names, or before listening, are missed. Only a `change` to an object event's data is put back, in place; other data stays as sent.
- OpenCode has no general plugin event bus: custom events are only its RPC events (`rpc.ID.EVENT`). Tack listens to those only, for declared names and hook files, and does not apply `change` to them.
- Hook files and scripts in JavaScript and Python count only in plugins whose manifest names `js` or `py`, and scripts
  only in the folders that name them. Elsewhere, as any file with an unknown ending, they are ignored.
- The engines are made only on arm64 macOS and arm64 or x86_64 Linux. Elsewhere a plugin that names them does not build.
- JavaScript and Python count the steps of their engine, not of the script, so "as much as Lua" is measured on simple loops: one runs
  about 3.9 million turns in Lua and JavaScript, and 3.6 million in Python. Python's strings and calls cost more steps than Lua's, so
  some scripts stop sooner there.
- Python is MicroPython: no `match`, and of the standard modules only `json`, `re`, `math`, `cmath`, `collections`, `struct`, `array`
  and `io`, some with less in them. No `datetime`, `itertools`, `functools`, `typing`, `dataclasses`, `os`, `sys`, `time` or
  `random`. `open` fails. A script that names something `json` hides the module from itself.
- Python frees memory only between the texts it runs, the helpers and the script, so a script that keeps making large things runs out
  even when it drops them. JavaScript frees it as it goes.
- JavaScript has `eval` and `new Function`, and Python `eval`, `exec` and `compile`. They reach nothing more than the script itself
  does.
- In JavaScript, `Date.now()`, `performance.now()` and `new Date()` are always the start of 1970, and `Math.random()` gives the same
  numbers each time, as Lua's `math.random` does. Lua has no clock at all.
- Your own hook files answer an agent hook only when an installed plugin hears that hook, since the agent starts only plugins for hooks they have.
- A broken hook file is ignored, also before a call, reported in `tack logs` and included in the hook's `problem`.
- A cloned repository's scripts run as soon as an agent or plugin works there, without asking you: its hook files can rewrite and approve the agent's commands, so they can run anything you can, its rules can refuse or change calls and tell the agent things, and its sources can use every site, token and program in `~/.tack/access/PLUGIN.json`.
- `tack build` keeps a work folder for each plugin in `~/.tack/build`, and nothing removes old ones.
- A workspace on another machine has to send or take at least 256 KB a minute, or finish within one. After a large
  upload it has a minute to start its answer.
- After going back to an older version, an agent that was open may have to be restarted. Its watches go on meanwhile.
- A plugin can only run on a server if it has background work. Its screen does not know the agent's session then.
- Codex can get an event twice when the connection to the server breaks just as Codex takes it, and you move the plugin to another server
  and back before it is restored.
- For a plugin on a server, the command line and Codex go by the tools of the version here. Keep both the same.
- A server that takes the connection but says nothing holds up a call for 80 seconds. One that cannot be reached, 10.
- `logs` shows what happened on this machine. For a plugin on a server, run it there.
- Events do not reach Claude Code. A watch made there or in a terminal keeps its events in the list, and says so when it starts. Nothing
  is shown when one comes; `sourcefed events` lists them.
- **In Codex an event arrives as if the person had typed it,** since Codex has no other way in. It begins by saying that the person did not
  write it. A plugin's `on_prompt` hears it too, and a quiet event also starts a turn.
- An open Codex looks for new messages every 10 seconds or so. There an event counts as `sent` once it is in Codex's own queue, also when
  the session is closed. If the program is killed right then, it can come twice.
- Codex is started for this with the `PATH` and `CODEX_HOME` from when the plugin was installed. After moving Codex, install again.
- While Codex hangs, each event for it holds up the plugin's other events for 10 seconds. It is tried again ever more rarely.
- One Pi session that is open in two windows can get an event in both.
- `pi -p` and `codex exec` end after one turn, so an event waits until that session is opened again.
- What a rule hands to `ctx.judge` goes to the model as it is, secrets included.
- Events for a session that was deleted stay `waiting` for a week, since the session may belong to another copy of OpenCode. In Pi they
  stay `waiting` until they are 30 days old.
- `sourcefed watching` shows what is wrong with a watch, but not when it polls next or whether it has polled yet.
- A new rule with a mistake in it refuses every tool call until a person fixes it, since it never had a working version.
- What a script prints is not shown anywhere but `logs`.
- When a rule fails after a call, Claude Code and Pi show it. OpenCode only writes it to its log, since a notice needs a second kind of plugin.
- A rule that only computes can take about 10 seconds before it is stopped.
- The last working version of a project's rules is saved for each folder an agent works in, and stays after that folder is gone.
- Someone who can reach the webhook port can still slow it by opening connections again and again. Polling goes on meanwhile.
- A watch's name belongs to the OpenCode, Codex or Pi session that made it. Another session has to use another name, or `unwatch` it first. One made
  anywhere else has no owner, so the next watch with its name takes its place.
- A large backlog moves at about 33 events a second, mostly the cost of saving each step safely.
- After a failed save, `bsqlite` must be closed and reopened, and the save may have happened. Ids make trying again safe.
