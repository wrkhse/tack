# What to build next

**Status:** step 1 is built, tested on macOS and independently reviewed, 26 Dec 2026. What the review found is fixed or listed
under known limits. Steps 2 to 5 are plans. Nothing here has run on Linux.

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

Users only see the plugin's own commands. Tack supplies the first row; the plugin defines the rest. `trust` counts for every plugin at once.

| Program      | Commands                                                                     |
| ------------ | ---------------------------------------------------------------------------- |
| Every plugin | its tools, plus `install AGENT`, `install AGENT --remove`, `mcp` and `trust` |
| `sourcefed`  | `watch`, `watching`, `unwatch`, `send`, `events`                             |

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

## Parts: only what a plugin uses

The daemon, saving and Lua are separate Blood packages. `tack build` looks at which of Tack's services the author's code
names and puts in only those parts. There is no list to write; the `Parts` list in an earlier version of this page is gone.

| Plugin      | Uses               | Size   |
| ----------- | ------------------ | ------ |
| `files`     | Tools only         | 0.9 MB |
| `todos`     | Tools only         | 0.9 MB |
| `sourcefed` | Tools, daemon, Lua | 6.4 MB |

**A plugin's code gets nothing but Tack's services.** The generated program calls it from two functions that hold those
services and no others, so code that reaches for the disk or the network does not compile. An earlier form of this had a
hole: access hidden in a layer or in background work got through. Both are now tests in `test/author.py`.

**A plugin has no daemon or the shared one.** There is no private daemon (Steven, 26 Dec 2026). The shared one already keeps
each plugin's work separate.

## What an author writes

A tool is an ordinary Blood function with a comment and `@derive(tack.ReadTool)` or `@derive(tack.WriteTool)`.
`tack build` finds them all, so there is no list to keep.

Background work is an ordinary Blood function that runs in the plugin's own program, so it can loop and wait as it
likes. Lua runs there too. The plugin decides which functions its Lua files get: Sourcefed adds `receive`, Chauffeur
will add `judge`.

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

## What was tested before building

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

| Part                              | Planned lines | Built | Where                                                     |
| --------------------------------- | ------------- | ----- | --------------------------------------------------------- |
| **1b.** `tack new`, `tack build`  | ~120          | 164   | `main/author.blood`                                       |
| **1c, 1d.** Shared daemon, saving | ~240          | 354   | `tack/background.blood`, `daemon/`, `keeper/`             |
| **1e.** Sourcefed                 | ~120          | 242   | `sourcefed/`, `lua_scripts/`, `plugin/scripts.blood` (43) |

Lines are counted as in [RFC.md](RFC.md): no blank lines, comments or tests. Step 1 took 760, about 60% more than estimated.
Tack is now 2,607 lines. That includes the small Sourcefed and 866 lines of the old `host/`, and leaves out the example
plugins and 1,347 lines of Lua sources and rules.

| Check                                          | Result                                                                             |
| ---------------------------------------------- | ---------------------------------------------------------------------------------- |
| 20 programs start at once, 50 times            | Always one daemon                                                                  |
| 400 kills of the daemon and of watches         | 4,106 events: none lost, none twice, all in order. The database is intact          |
| A third of the daemon's answers thrown away    | 60 lines, each counted once                                                        |
| A caller that is slow or does not read         | Holds the others up for a second at most                                           |
| A program left over from a killed daemon       | The new one waits for it, so the same work never runs twice at once                |
| Trust taken away while a script runs           | It stops, and its unread lines wait                                                |
| A program with a newer daemon starts           | It takes over. 200 events from old and new programs arrive; the old go on using it |
| A broken and an endless Lua file               | Only their own watch stops, with the reason shown. A fix counts at once            |
| Project, home and shipped versions of a script | The nearest trusted one runs, takes over while running and keeps the state         |
| The caller's secrets                           | Not in the environment of the daemon or a watch                                    |
| Saving to the disk's own storage               | On. `send` takes 10 ms in place of 4 ms. A real power cut was not tried            |

**Stop and rethink if** `bsqlite` loses or damages data, or two daemons ever run at once.

**Settled, and still open**

- **Where an author gets the Tack library:** settled. It comes in a `library` folder beside `tack`, so the two always match.
- **An agent that runs its tools in a sandbox** could start the daemon inside that sandbox, and pass on its environment.
  It starts with a clean environment, but the sandbox was not tried. The proof does this through launchd and systemd, which may be the answer here too.
- **An endless loop in Lua.** Lua's own step limit counts over a script's whole life, and stopped a healthy source after
  123,454 events in a trial. Such a source now starts again from its saved state after a short wait. An endless script was
  tested; a healthy one that reaches the limit was not.

## After that

| Step                    | A person can                                                                                   | Gate                                                                                    |
| ----------------------- | ---------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| 2. Filter and deliver   | Get an event in OpenCode, and drop some with a Chauffeur rule, including one that asks a model | Allow, drop, model failure and offline agent each end in a recorded result              |
| 3. Real sources         | Watch GitHub, Jira, Slack and feeds through Sourcefed                                          | The 38 recorded polls, 8 webhooks and 400 kills pass; Tack's own source code is deleted |
| 4. Every agent          | Use one plugin in Claude Code, OpenCode, Codex and Pi, with all of Rust's hooks                | Rust's hook tests pass in all four                                                      |
| 5. Safe to replace Rust | Upgrade, trace an event, and go back if needed                                                 | Security review with nothing serious open, and a practised rollback                     |

## How big it gets

Each estimate comes from similar code that already exists. The last column assumes that it is as far off as step 1's was.

| Step                    | What is added                                                                                                  |     Added | Removed | If 60% too low |
| ----------------------- | -------------------------------------------------------------------------------------------------------------- | --------: | ------: | -------------: |
| Now                     |                                                                                                                |     2,607 |         |          2,607 |
| 2. Filter and deliver   | Outcomes and retries 90, plugins asking each other 70, OpenCode sessions 110, Chauffeur 120, asking a model 90 |       480 |       0 |            770 |
| 3. Real sources         | Webhooks 100, shared rate limits 40, checked fields and status 60, allowed hosts 20                            |       220 |     161 |            350 |
| 4. Every agent          | Eight hooks and their answers 150, Claude Code 80, OpenCode 100, Codex 130, Pi 130                             |       590 |     370 |            940 |
| 5. Safe to replace Rust | Traces 170, upgrade and rollback 110, removing old events 20                                                   |       300 |       0 |            480 |
| **Total after step 5**  |                                                                                                                | **3,666** |         |      **4,616** |

- **If the estimates hold: about 3,670 lines.** If they are as far off as step 1's: about 4,620, which is 220 over the
  budget of 4,400 and well under the 6,000 at which RFC.md says to stop.
- **Step 4 is the largest and least certain.** Nothing has been tried in Codex or Pi yet.
- **Not included:** sending traces to an outside service, any secret store besides token files, and the parts of today's
  Sourcefed and Chauffeur that no step names.

## Decided by Steven, 26 Dec 2026

An author chooses no daemon or the shared one. This replaces the earlier decision that they could also have their own.

## Defaults to use unless Steven objects

- **Lua comes first.** Python and TypeScript are added as parts when a real plugin needs them.

None of these affects step 1's design:

1. **After a restart of the computer, watches resume when the first plugin runs.** Starting at login is an option.
2. **If the model cannot answer, the event is still delivered,** with a warning. Sourcefed does this today.
3. **If an agent cannot be woken, the event waits for its next turn,** and `install` says so for that agent.

## Known limits

- `tack` builds for the machine it runs on. Building on a Mac for Linux failed at the last stage, for lack of Linux
  library files. Until that is solved, Linux programs are built on Linux, which works.
- An event is kept once for each id. A source has to give the same thing the same id each time.
- A line that makes a script fail stays first in the queue, and the error is shown. Dropping it silently would lose an event.
- One message holds at most 4 MB. Events are kept forever; nothing removes old ones yet.
- A script that is a symlink is followed, since people link their own settings. A project has to be trusted either way.
- After a failed save, `bsqlite` must be closed and reopened, and the save may have happened. Ids make trying again safe.
