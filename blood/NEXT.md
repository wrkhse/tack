# What to build next

**Status:** draft for Steven's review, 26 Dec 2026. Nothing here is built. Based on a fresh design by GPT-6.3 Astra that
did not start from the Rust plan, then checked and changed where the tests below disagreed.

## The idea

**A plugin can wait.** Tools and hooks stay as they are: a short call in a fresh Wasm instance. A plugin can also start
a **job**: a named Blood function that runs until it needs something, sleeps, and carries on where it was, with its
variables intact. That is all a background plugin is.

Everything else follows from it:

- **Lua runs inside the plugin,** so the plugin decides which functions its Lua files get. Sourcefed adds `emit`;
  Chauffeur adds `judge`. Tack knows about neither.
- **A job may die at any time.** The daemon saves what matters and starts the job again from there. Variables are lost;
  saved events are not.
- **Plugins meet through named events.** Sourcefed announces an event, Chauffeur listens and may drop it. The daemon
  makes an ordinary call to each listener, so there are no sockets between plugins.

For a person writing a source, it looks like this. They choose when to ask, wait and emit:

```lua
function source(ctx)
  while true do
    local id, text = ctx.receive():match("^(%d+):(.+)$")
    ctx.emit(id, text)   -- returns once the event is safely saved
  end
end
```

## What was tested

Throwaway programs on macOS, using the proof's Wasmtime code. None of it ran inside the daemon.

| Question                                        | Result                                                                                             |
| ----------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| Can Lua run inside a plugin and call `emit`?    | Yes. It slept inside a Lua loop and carried on                                                     |
| What does a sleeping job cost?                  | About 0.1 MB, and no thread. 1,000 took 101 MB                                                     |
| How fast does it wake and emit?                 | About 7 millionths of a second, before saving                                                      |
| Can one source run for a long time?             | 5 million events, 0.1 MB of growth                                                                 |
| Is an endless loop stopped?                     | Yes, in under 2 ms, by Wasm's work limit                                                           |
| Can Blood's own SQLite, `bsqlite`, hold events? | 200 kills while writing: nothing reported as saved was lost, and position and events always agreed |
| What does saving cost?                          | About 0.6 ms for an event with its position                                                        |

**Not tested:** jobs inside the real daemon, power loss, larger scripts' memory, a model call from a rule, and Linux.

## What changed from Astra's design

- **Lua's own step limit goes.** It counts over the whole life of a script, so with the standard limit a healthy source
  stopped after 123,454 events. Wasm's limit, renewed each time the job wakes, replaces it. Lua's memory limit stays.
- **`bsqlite` instead of our own SQLite binding.** Less code, and no C.
- **No JSON file per plugin.** What a plugin reaches stays declared in Blood. Generating the nine-line entry file each
  plugin has can wait until there are more plugins.

## Step 1: one source that waits

**Afterwards a person can** start a watch, send it lines, and see each one arrive as an event, while other tools keep
working and even if the daemon is killed. Events go to a list you can print, not yet to an agent.

```bash
tack call sourcefed watch --name builds
tack send builds "17:Build failed"
tack events
```

| Part                                                                                                                  | Lines | Check                                                                                                         |
| --------------------------------------------------------------------------------------------------------------------- | ----: | ------------------------------------------------------------------------------------------------------------- |
| **1a. Jobs.** A plugin starts, stops and lists named jobs. The daemon parks a waiting one and wakes it with input     |  ~200 | 100 jobs sleep while Files answers as fast as before. A job in an endless loop is stopped, and the rest go on |
| **1b. Saving.** `bsqlite` holds jobs, unread input, position and events. `emit` saves the event and position together |  ~120 | 400 kills: no event lost, no id stored twice, and every job comes back                                        |
| **1c. Sourcefed.** A small plugin that runs a Lua file with `receive` and `emit`                                      |   ~80 | Two lines give two events, in order. A broken Lua file pauses its own watch, with the reason shown            |
| **1d. Restarting.** A job that fails starts again after a growing wait; a saved Lua file restarts its job             |   ~60 | A source that always fails does not keep the daemon busy. A good save resumes from the saved position         |

About 460 lines, an estimate. Every existing test must still pass. The old sources stay until step 3, so nothing that
works now is lost.

**Stop and rethink if** `bsqlite` loses or damages data in any kill test, or sleeping jobs slow down ordinary calls.

## After that

| Step                    | A person can                                                                         | Gate                                                                                    |
| ----------------------- | ------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| 2. Filter and deliver   | Get an event in OpenCode, and drop some with a rule, including one that asks a model | Allow, drop, model failure and offline agent each end in a recorded result              |
| 3. Real sources         | Watch GitHub, Jira, Slack and feeds through Sourcefed                                | The 38 recorded polls, 8 webhooks and 400 kills pass; Tack's own source code is deleted |
| 4. Every agent          | Use one plugin in Claude Code, OpenCode, Codex and Pi, with all of Rust's hooks      | Rust's hook tests pass in all four                                                      |
| 5. Safe to replace Rust | Upgrade, trace an event, and go back if needed                                       | Security review with nothing serious open, and a practised rollback                     |

Astra estimates 4,171 lines at the end, against the budget of 4,400. That is not reliable yet: measure again after
step 1.

## Defaults to use unless Steven objects

Neither affects step 1.

1. **If the model cannot answer, the event is still delivered,** with a warning. Sourcefed does this today.
2. **If an agent cannot be woken, the event waits for its next turn,** and `install` says so for that agent.

## Known limits

- An event can arrive twice if the daemon dies just after handing it over. It keeps the same id, so it can be recognised.
- `bsqlite` does not force data to the disk's own storage unless asked (`fullfsync`). A kill is safe either way; a power
  cut may not be. Step 1b measures what turning it on costs.
- After a failed save, `bsqlite` must be closed and reopened, and the save may have happened. Ids make trying again safe.
