# What to build next

**Status:** draft for Steven's review, 26 Dec 2026. Nothing here is built. It replaces this morning's version, in which
users had to install Tack and plugins ran as Wasm.

## The idea

**Each plugin is one small program, and nobody installs Tack.** Tack is the library inside it. You install Sourcefed or
Chauffeur, and that is all.

**Programs share one daemon, which the first one starts.** Every program carries the same daemon code. A program that
needs the daemon and finds none starts it; the others connect to it. If it dies, the next program that needs it starts
it again.

```mermaid
flowchart LR
    A[Agent] --> S[sourcefed]
    A --> C[chauffeur]
    A --> F[files]
    S <--> D[shared daemon<br>started by whichever came first]
    C <--> D
    D --> B[(saved events<br>and positions)]
```

- **The daemon only saves, passes on and wakes.** It never contains a plugin's code, because it may have been started by
  a different plugin. When a plugin has work to do, the daemon starts that plugin's own program.
- **A plugin with only tools never needs it.** Files runs by itself.
- **Plugins meet there.** Sourcefed hands over an event, the daemon asks Chauffeur, and Chauffeur may drop it.

## Commands

Users only see the plugin's own commands. Tack supplies the first row; the plugin defines the rest.

| Program      | Commands                                                            |
| ------------ | ------------------------------------------------------------------- |
| Every plugin | its tools, plus `install AGENT`, `install AGENT --remove` and `mcp` |
| `sourcefed`  | `watch`, `watching`, `unwatch`, `try`                               |
| `chauffeur`  | `trust`                                                             |

## The `tack` command is for authors

Users never see it. It saves a plugin author from setting up a build:

| Command         | What it does                                                                                      | When   |
| --------------- | ------------------------------------------------------------------------------------------------- | ------ |
| `tack new NAME` | Makes a folder with one Blood file: a working plugin with one tool                                | Step 1 |
| `tack build`    | Writes everything else the build needs, out of sight, and makes the program. Says what it reaches | Step 1 |
| `tack dev`      | Rebuilds on save and keeps the plugin connected to an agent                                       | Step 2 |
| `tack release`  | Makes the programs for macOS and Linux, ready to publish                                          | Step 5 |

The author writes only the plugin. `tack build` writes the package files and the program's starting point, and fetches
the right compiler.

## Parts: how a plugin says what it uses

Each optional part is a separate Blood package: the daemon, saving, Lua, and later others. An author attaches parts by
listing them, and only listed parts end up in the program. This is the original plan's `.register(...)`, but the
compiler checks it.

```blood
/// The parts this plugin is made of.
layer Parts = { daemon.Shared, lua_scripts.Scripts, Emit }

/// What this plugin gives its scripts, whatever language they are in.
layer Emit: tack.Functions needs { tack.Daemon } {
    fn names() -> Vec<str> { ["emit"] }
    fn call(name: str, args: Vec<str>) -> str fails { tack.Refused } {
        tack.Daemon.save(args[0], args[1])?
        "saved"
    }
}
```

- **To change a part, change its name in the list.** `daemon.Own` in place of `daemon.Shared` gives the plugin a daemon to
  itself, and it then cannot exchange events with other plugins. A plugin with neither has no daemon.
- **A script language is a part.** `emit` is written once and works in every attached language. Python and TypeScript run
  as separate processes, using the Python or Bun the user has installed. Lua is inside the program.
- **Anyone can write a part.** It is an ordinary package that supplies one of Tack's services, so Tack keeps no list.

A small version with a daemon part that only prints, a Lua part and a Python part was built and run:

| Tried                               | Result                                                             |
| ----------------------------------- | ------------------------------------------------------------------ |
| Lua and Python, both calling `emit` | Both reach the same `emit`. 0.9 MB                                 |
| Lua only                            | 0.6 MB                                                             |
| `daemon.Own` in place of `.Shared`  | Works, with nothing else changed                                   |
| Using Python without attaching it   | Does not compile; the error names Python                           |
| `emit` without a daemon             | Does not compile; the error names the daemon                       |
| Both daemons attached               | Does not compile, but the error does not say which two parts clash |

**Not solved yet:** a part in this list cannot take settings, such as the hosts an HTTP part may reach. TypeScript was not
tried. Parts that add their own commands were not tried either.

[SOURCEFED.md](SOURCEFED.md) shows a whole plugin built this way.

## What an author writes

A tool is an ordinary Blood function with a comment and `@derive(tack.ReadTool)` or `@derive(tack.WriteTool)`.
`tack build` finds them all, so there is no list to keep.

Background work is an ordinary Blood function that runs in the plugin's own program, so it can loop and wait as it
likes. Lua runs there too. The plugin decides which functions its Lua files get: Sourcefed adds `emit`, Chauffeur adds
`judge`.

```lua
function source(ctx, state)
  while true do
    local id, text = ctx.receive():match("^(%d+):(.+)$")   -- saves the last round before it waits
    state.last = id
    ctx.emit({ id = id, summary = text })
  end
end
```

`state` is a table that lasts. Each time the source waits, its new events and its state are saved together, or neither is.
A program may die at any time: the daemon starts it again from the last save, and only the unfinished round is repeated.

Scripts are found by name, nearest first: the folder the work was started in and its parents up to the repository's root
when that is trusted, then home, then the plugin's own. Saving a script swaps it in at the source's next sleep, or during
one, and a version that does not compile is never swapped in. [SOURCEFED.md](SOURCEFED.md) shows
this working for sources. Rules from all levels are to run together, which is only partly built.

## What was tested

Small throwaway programs on macOS. Nothing here ran on Linux.

| Question                                                   | Result                                                                                             |
| ---------------------------------------------------------- | -------------------------------------------------------------------------------------------------- |
| How big is a plugin?                                       | Files is 1.1 MB. A test program with Lua and SQLite is 5.4 MB. Today's `tack` is 15.3 MB           |
| Can the rest be generated from one author file?            | Yes. A 15-line notes plugin became a working 1.0 MB program in 4 seconds                           |
| Can 20 programs starting together end up with two daemons? | No, in 50 tries. The slowest try took about half a second                                          |
| Does work survive the daemon dying?                        | 161 kills while six programs sent 9,000 events: all arrived, 22 of them twice                      |
| Can a newer plugin replace an older daemon?                | Yes. The old one stepped aside, and all 1,800 events from old and new programs arrived             |
| Can Blood's own SQLite, `bsqlite`, hold events?            | 200 kills while writing: nothing reported as saved was lost, and position and events always agreed |
| What does saving cost?                                     | About 0.6 ms for an event with its position                                                        |

## What this gives up

**Wasm no longer contains a plugin.** Installing one means trusting its author, as with any program. Wasm inside the
author's own program would not change that, because the author builds that part too. Blood still refuses to compile
plugin code that uses something it did not declare, which catches mistakes.

## Step 1: two programs, one daemon

**Afterwards an author can** make a plugin with `tack new` and `tack build`. **A person can** run a small Sourcefed without installing Tack, start a watch, send it lines, and see each
one arrive as an event, even if the daemon or Sourcefed is killed. Events go to a list you can print, not yet to an
agent.

```bash
sourcefed watch builds
sourcefed send builds "17:Build failed"
sourcefed events
```

| Part                                                                                                          | Lines      | Check                                                                                             |
| ------------------------------------------------------------------------------------------------------------- | ---------- | ------------------------------------------------------------------------------------------------- |
| **1a. Own programs, made of parts.** Files and Todos become programs. Wasm, Wasmtime and the plugin folder go | ~100, −390 | Today's file, symlink and escape checks pass. Two programs changing one file at once lose nothing |
| **1b. `tack new` and `tack build`.** Generate everything around the author's file                             | ~120       | A new plugin works in an empty folder. Files and Todos are built the same way, by hand no longer  |
| **1c. Shared daemon.** Started by the first program, connected to by the rest, replaced by a newer one        | ~120       | The three daemon tests above pass with the real code                                              |
| **1d. Saving.** `bsqlite` holds watches, unread input, positions and events                                   | ~120       | 400 kills: no event lost, no id stored twice, every watch comes back                              |
| **1e. Sourcefed.** Runs a Lua file with `receive` and `emit`, and starts it again after a growing wait        | ~120       | A broken or endless Lua file pauses only its own watch, with the reason shown                     |

About 580 lines added and 390 removed, estimates. The rules and old sources are moved, not rewritten, until steps 2 and 3.

**Stop and rethink if** `bsqlite` loses or damages data, or two daemons ever run at once.

**To settle while building**

- **Where an author gets the Tack library.** Proposed: it comes inside `tack`, so the two always match. Not tried.
- **An agent that runs its tools in a sandbox** could start the daemon inside that sandbox, and pass on its environment.
  The daemon has to start clean. The proof does this through launchd and systemd, which may be the answer here too.
- **An endless loop in Lua.** Lua's own step limit counts over a script's whole life and stopped a healthy source after
  123,454 events. Proposed: when it is reached, start again from the saved position if any event was saved since the last
  start, and pause the watch if not.

## After that

| Step                    | A person can                                                                                   | Gate                                                                                    |
| ----------------------- | ---------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| 2. Filter and deliver   | Get an event in OpenCode, and drop some with a Chauffeur rule, including one that asks a model | Allow, drop, model failure and offline agent each end in a recorded result              |
| 3. Real sources         | Watch GitHub, Jira, Slack and feeds through Sourcefed                                          | The 38 recorded polls, 8 webhooks and 400 kills pass; Tack's own source code is deleted |
| 4. Every agent          | Use one plugin in Claude Code, OpenCode, Codex and Pi, with all of Rust's hooks                | Rust's hook tests pass in all four                                                      |
| 5. Safe to replace Rust | Upgrade, trace an event, and go back if needed                                                 | Security review with nothing serious open, and a practised rollback                     |

The budget stays at 4,400 lines. Measure again after step 1.

## Decided by Steven, 26 Dec 2026

An author chooses no daemon, the shared one or their own.

## Defaults to use unless Steven objects

- **Lua comes first.** Python and TypeScript are added as parts when a real plugin needs them.

None of these affects step 1's design:

1. **After a restart of the computer, watches resume when the first plugin runs.** Starting at login is an option.
2. **If the model cannot answer, the event is still delivered,** with a warning. Sourcefed does this today.
3. **If an agent cannot be woken, the event waits for its next turn,** and `install` says so for that agent.

## Known limits

- `tack` builds for the machine it runs on. Building on a Mac for Linux failed at the last stage, for lack of Linux
  library files. Until that is solved, Linux programs are built on Linux, which works.
- An event can arrive twice if the daemon dies just after saving it. It keeps the same id, so it can be recognised.
- `bsqlite` does not force data to the disk's own storage unless asked (`fullfsync`). A kill is safe either way; a power
  cut may not be. Step 1d measures what turning it on costs.
- After a failed save, `bsqlite` must be closed and reopened, and the save may have happened. Ids make trying again safe.
