# What to build next

**Status:** steps 1 to 3 are built, tested on macOS and independently reviewed, 26 Dec 2026. What the reviews found is fixed or
listed under known limits. The first part of step 4, rules in Chauffeur, is built, tested and reviewed. The second and third, Codex, Pi and
the other hooks, are built, tested and reviewed; the fixes since then are tested but not reviewed again. Step 5 is built,
tested and reviewed for security; the fixes since then are tested. All suites also pass on Linux arm64, the real agents included.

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
- **Plugins ask each other directly.** Sourcefed starts Chauffeur's program for each event, and Chauffeur may drop it. The
  daemon stays out of it, so a slow model never holds up anyone else.

## Commands

Users only see the plugin's own commands. Tack supplies the first row; the plugin defines the rest. `trust` counts for every plugin at once.

| Program      | Commands                                                                                       |
| ------------ | ---------------------------------------------------------------------------------------------- |
| Every plugin | its tools, plus `install AGENT [--remove]`, `upgrade`, `rollback`, `mcp` and `trust`           |
| `sourcefed`  | `watch`, `watching`, `unwatch`, `send`, `events`, `trace`, `sources`, `try-source`, `webhooks` |

## The `tack` command is for authors

Users never see it. It saves a plugin author from setting up a build:

| Command         | What it does                                                                                      | When   |
| --------------- | ------------------------------------------------------------------------------------------------- | ------ |
| `tack new NAME` | Makes a folder with one Blood file: a working plugin with one tool                                | Step 1 |
| `tack build`    | Writes everything else the build needs, out of sight, and makes the program. Says what it reaches | Step 1 |
| `tack dev`      | Rebuilds on save and keeps the plugin connected to an agent                                       | Step 2 |
| `tack release`  | Makes the programs for macOS and Linux, ready to publish. Needs a Mac                             | Step 5 |

The author writes only the plugin. `tack build` writes the package files and the program's starting point, and fetches
the right compiler.

## Parts: only what a plugin uses

The daemon, saving, Lua and the web server are separate Blood packages. `tack build` looks at which of Tack's services the author's code
names and puts in only those parts. There is no list to write; the `Parts` list in an earlier version of this page is gone.

| Plugin      | Uses        | Size   |
| ----------- | ----------- | ------ |
| `files`     | Tools only  | 0.9 MB |
| `todos`     | Tools only  | 0.9 MB |
| `sourcefed` | All of them | 7.8 MB |

**A plugin's code gets nothing but Tack's services.** The generated program calls it from two functions that hold those
services and no others, so code that reaches for the disk or the network does not compile. An earlier form of this had a
hole: access hidden in a layer or in background work got through. So did code in the name of a Lua file. All are now tests in
`test/author.py`.

**A plugin has no daemon or the shared one.** There is no private daemon (Steven, 26 Dec 2026). The shared one already keeps
each plugin's work separate.

## What an author writes

A tool is an ordinary Blood function with a comment and `@derive(tack.ReadTool)` or `@derive(tack.WriteTool)`.
`tack build` finds them all, so there is no list to keep.

Background work is an ordinary Blood function that runs in the plugin's own program, so it can loop and wait as it
likes. Lua runs there too. The plugin decides which functions its Lua files get: Sourcefed adds `receive`, Chauffeur
adds `judge`.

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
this working for sources. Rules from all levels run together.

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

## Step 2: events reach the agent, filtered

**A person can now** ask an agent in OpenCode to watch something. Its events arrive in that session and wake the agent, unless a
Chauffeur rule drops them.

```bash
sourcefed install opencode
chauffeur install opencode    # optional; from now on it is asked about every event
sourcefed events              # what happened, and what became of each event
```

A rule is a Lua file in `~/.config/chauffeur/events`, or in `.chauffeur/events` of a project you trust. It drops an event by
returning why:

```lua
function event(ctx, e)
  if e.summary:find("%[bot%]") then return "bot" end
  if ctx.judge("Is this only a routine success?", e.summary) > 0.8 then return "routine" end
end
```

```mermaid
stateDiagram-v2
    direction LR
    [*] --> new: saved
    [*] --> kept: watch made outside an agent
    new --> dropped: a rule said so
    new --> waiting: let through
    new --> new: failed, tried again later
    waiting --> sent: in the session
```

- **The daemon starts `sourcefed deliver`** when an event is due. That program asks the other plugins and decides.
- **OpenCode looks for messages** when it opens a project and whenever the daemon writes to `~/.tack/letters`. Nothing polls.
- **The model** is Google's `gemini-decision-2` unless `~/.tack/model.json` names another. Its key is in `~/.tack/tokens/model`.

| Check                                               | Result                                                        |
| --------------------------------------------------- | ------------------------------------------------------------- |
| An event in the real OpenCode                       | Reaches the session that watches, and wakes it when idle      |
| A rule, or the model, says to drop it               | Not sent; the rule and its reason are recorded                |
| The model fails, is slow, or has no key             | Sent with a warning, and the reason is recorded               |
| A broken, endless or missing filter                 | The same                                                      |
| OpenCode is off                                     | The event waits, and arrives when the project is opened again |
| 150 kills of the daemon, deliveries and watches     | 237 events: each odd one dropped, each even one sent          |
| A session that is closed, gone, or refuses messages | Holds up only its own events                                  |
| 252 messages waiting, 90 of them large              | They come in pages, each once                                 |
| A filter that never answers                         | Costs a minute once, and is then left alone for five          |
| The program was moved or updated                    | All its watches go on with the one last used                  |
| Time from `send` until it is ready for the agent    | About 80 ms without a filter                                  |

The models in these tests were stand-ins; Google's real one was not called.

**It took 431 lines, against an estimate of 480.** 66 of them came from the review. Tack is now 3,038 lines.

## Step 3: real sources

**A person can now** watch GitHub, Jira, Slack, a Yab feed or a schedule. Tack's old source code is deleted.

```bash
sourcefed sources             # what can be watched, and which fields each takes
sourcefed watch --name pr --source github --input '{"repo":"wrkhse/tack","prNumber":7}'
sourcefed webhooks            # optional: GitHub and Slack wake a watch, so it need not wait for its next poll
```

- **You decide what Sourcefed may reach,** in `~/.tack/access/sourcefed.json`. [SOURCEFED.md](SOURCEFED.md) shows the file. A source never
  sees a token.
- **A webhook brings no event itself.** It only wakes the watches it is about, and they ask the site as usual. So a forged,
  repeated or lost delivery can neither invent an event nor lose one.
- **A rate limit holds every watch of that source,** also one that a webhook wakes. Watches of one source poll in turn.
- **A webhook wakes a watch 15 seconds after its last poll at the soonest,** so that nobody can use up a site's limit by
  commenting a lot.

| Check                                          | Result                                                                |
| ---------------------------------------------- | --------------------------------------------------------------------- |
| 38 polls recorded from today's Sourcefed       | Same requests, events, positions and errors                           |
| 8 webhooks recorded from it                    | Accepted or refused as today; each wakes only the watches it is about |
| 406 kills while polling                        | 116 polls, each told once, in order                                   |
| 20 hostile sources                             | Each fails with its reason and reaches nothing                        |
| Unsigned, changed, broken or 1.1 MB deliveries | Refused, and the listener goes on                                     |
| 290 connections that say nothing               | Hold the listener up for seconds, not for good                        |
| Wrong or misspelled input                      | Refused with the fields the source takes                              |

The sites in these tests were stand-ins. No real account was used, and nobody has pointed a real webhook at it.

The review found nothing that forges a delivery, leaks a token to another site or loses an event. It found that webhooks and
many watches at once could use up a site's limit, that silent connections could block the listener, and smaller things. Those
are fixed, each with a test. The fixes themselves were not reviewed again.

**It took 393 lines, against an estimate of 220,** and 568 old ones went. Tack is now 2,863 lines.

## Step 4, first part: rules in Chauffeur

**A person can now** install Chauffeur in Claude Code or OpenCode, and it keeps the agent to their rules. It brings nine of today's
rules with it. No daemon is needed: the agent starts `chauffeur` around each tool call. The old program is gone, and `tack` is
only for authors.

```bash
chauffeur install claude      # or opencode
chauffeur rules               # which rules count in this folder
```

A rule is a Lua file in `~/.config/chauffeur/tools`, or in `.chauffeur/tools` of a project you trust. Helpers go in `lib` beside it.

```lua
cooldown = 120   -- seconds before one session hears the same words again

function tool_before(ctx, call)   -- the text refuses the call
  if call.input.command == "git push --force" then return "Ask before a force push." end
end

function tool_after(ctx, call)    -- the text is told to the agent
end
```

- **To change or switch off a rule that comes with Chauffeur,** put a file with the same name in your own folder. An empty one switches it off.
- **A project only adds rules.** It cannot replace yours, ours, or the helpers they use. None of its files is opened before yours
  and ours are done, so it cannot hold them up. Only plain files up to 1 MB are read, and at
  most 256 files and 4 MB of a project.
- **All rules together get about 20 seconds.** After that the call is refused, before the agent would stop waiting and let it go on.
- **A plugin does this with one function,** `hook`. Tack translates each agent's own format.

| Check                                | Result                                                                                |
| ------------------------------------ | ------------------------------------------------------------------------------------- |
| 108 of today's Chauffeur's own cases | Same verdicts                                                                         |
| 26,297 recorded tool calls           | Same verdicts; 6 ms each in the middle, 99% under 10 ms                               |
| The real Claude Code and OpenCode    | A command is refused, another is commented on, and calls go on when Chauffeur is gone |
| A broken save                        | The last working version stays in use                                                 |
| Endless, greedy and failing rules    | Refuse the call before it, or are reported after it, within 0.1 s                     |
| 16 calls at the same moment          | The agent hears the words once                                                        |

The review found five serious faults. A helper of your own could make every call fail, a full disk switched the rules off, a
project could silence other rules or outlast them, and an old install blocked every call. Those are fixed, each with a test, and so
are the smaller ones, except those under known limits. The fixes themselves were not reviewed again.

**Coming from the first version of this proof:** rules in `~/.tack/rules` and `.tack/rules` are no longer read. Move them to the
folders above and give their functions `ctx` as first argument. Then delete the old `tack-rules` folder by hand, from
`~/.claude/skills` or `~/.config/opencode/plugins`. `TACK_WORKSPACE` no longer changes which project's rules count.

**It added about 150 lines,** and the last 298 of the old program went. Tack is now 2,716 lines.

## Step 4, second part: Codex

**A person can now** use any plugin in Codex, and Chauffeur keeps Codex to the same rules as the other agents.

```bash
chauffeur install codex       # and --remove to take it away
```

- **Codex reads plugins from marketplaces,** so each plugin gets a small one in `~/.tack/codex` with only itself in it. Codex adds and
  removes it with its own commands.
- **Installing also approves the plugin's hooks.** Codex runs a hook only once a person has approved it, and `codex exec` skips the
  others without a word. Steven decided on 27 Dec 2026 that `install` gives that approval, as the Rust version does. It approves
  only the plugin's own hooks and says so. `/hooks` in Codex shows them, and `--remove` takes the approval back.
- **We never work out the approval ourselves.** We ask Codex for its hooks and hand back the marks it gives them. Codex 0.180 already
  stores a second mark that the Rust version does not write.
- **Codex asks the person before a tool that writes,** as it does for every plugin. In `codex exec` nobody can answer, so such a tool has
  to be allowed in Codex's settings first.
- **Codex edits files with a tool called `apply_patch`,** and that is the name a rule sees there.

| Check, in the real Codex 0.180 with a scripted model | Result                                                                       |
| ---------------------------------------------------- | ---------------------------------------------------------------------------- |
| A plugin's own tool                                  | Called, with Codex's session and call in the log                             |
| Rules                                                | A command is refused, another is commented on, with no flag to skip approval |
| `--remove`                                           | Codex's settings are as they were, including someone else's approved hook    |
| Codex is not installed                               | Install says so; `--remove` still removes our files                          |

**It took 73 lines.** Tack is now 2,852 lines.

## Step 4, third part: Pi, and every hook

**A person can now** use any plugin in Pi, with `install pi`. **An author can** hear of everything an agent does, not only its
tool calls. Each hook is one function:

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

- **An agent starts the plugin only for the hooks it has.** `tack build` finds the functions, and refuses a misspelled one.
- **`install` says which of the plugin's hooks the agent lacks.**
- **When a hook fails, the agent goes on** and the reason is shown or logged. A plugin that has to refuse then does so itself, as
  Chauffeur does, also when it cannot read its rules. Only a call too large or too deep to read is refused for every plugin with
  `on_before`, since none could look at it.
- **`on_after` can give a plain text as the new result,** and each agent gets it in its own form. Where that cannot be done, the
  person is told and the result stays as it was. That is so for a failed tool in Claude Code and OpenCode, and in Claude Code for its own
  tools other than the shell and reading a file. There a plugin has to give the tool's own form.
- **Left out of the Rust version:** choosing which kinds of tool a hook is for, and hooks the agent does not wait for. The plugin starts
  for every tool call, about 5 ms each, and looks at the tool itself.

| Check, in all four real agents with a scripted model | Result                                                                  |
| ---------------------------------------------------- | ----------------------------------------------------------------------- |
| A plugin's own tool, and Chauffeur's rules           | Work in Pi as in the others                                             |
| A plugin with all eight hooks                        | Each agent raises every hook the table gives it, and each answer counts |
| A plugin that always has more to say                 | The agent gets one more turn, not an endless number                     |
| One hook fails                                       | The next still gets its turn                                            |
| The plugin's program is gone                         | The agent goes on. Pi first refused to start; that is fixed             |

**An independent review found six serious and nine minor defects.** The serious ones are fixed, each with a test:

| Found                                                                      | Now                                                       |
| -------------------------------------------------------------------------- | --------------------------------------------------------- |
| OpenCode dropped every rule when a plugin could not list its tools         | The rules still hold                                      |
| Chauffeur let a call through when it could not read the rules, or the call | It refuses                                                |
| A broken list from `on_tools` switched off all of a plugin's hooks         | The list stays as it was, and the reason is logged        |
| A changed result was ignored, or lost, in most agents                      | It works, or the person is told that it cannot            |
| Pi did not start when two plugins had a tool with one name                 | The second tool is left out, and the reason is logged     |
| `install codex` and `--remove` hung when Codex did                         | Both stop after 15 seconds and say so; ours is taken away |

Of the minor ones, five are fixed or mostly fixed. The rest are among the known limits.

Claude Code, OpenCode 2.6.7 and Pi 1.11 are the versions installed here. Codex was tested in 0.175, which this repository pins: on
27 Dec 2026 the installed 0.180 hung on this Mac even for `codex --version`.

**OpenCode has changed how a permission is refused** since the Rust version was written, so `Ask` in the Rust version no
longer refuses anything there. The review sent its answer to OpenCode 2.6.7, which rejected it, and the question stayed open.

**It added 215 lines, and the fixes 76.** Tack is now 3,143 lines.

## Step 5: upgrade, go back, and trace an event

```bash
./sourcefed upgrade          # run the new download once
~/.tack/bin/sourcefed rollback
~/.tack/bin/sourcefed trace builds 17
```

- **`install` keeps the program in `~/.tack/bin`,** and agents find it there whichever version it is. It does not matter how a person got
  the download. The version before it stays beside it.
- **`upgrade` puts a new version there and reconnects every agent that had the old one,** since versions can have different hooks. Running
  the new version's `install` does the same.
- **`rollback` swaps the two versions,** and the older one reconnects itself. If the version in place cannot run at all, run
  `~/.tack/bin/NAME.before rollback`. Its `upgrade` and `install` refuse, since they would overwrite the version that works.
- **Work in progress follows by itself.** The daemon sees within a second that a program was replaced and starts its work again
  from the saved state. It does the same for itself.
- **`trace` shows each step of an event with its time:** found, offered to the filters, waiting or dropped and why, and when the agent had
  it. The steps are saved together with the event's state, so they cost no extra writes.
- **Events lose their content after 30 days.** Their ids stay, or a source that tells of one again would bring it back.
- **The last agent's `--remove` leaves the program in `~/.tack/bin`,** because watches may still use it. It says so.

| Check                                               | Result                                                                                        |
| --------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| One upgrade and five switches while events arrive   | About 650 events, none lost, none twice, all in order; daemon, watch and both agents followed |
| A version that cannot run                           | The one before it takes its place, and the watches go on                                      |
| From the build before this one, with its saved data | Its events are all there. That build's own daemon cannot be used again after this upgrade     |
| 2,002 events older than 30 days                     | Cleared, and one that its source told of again stayed away                                    |

**The upgrade test found an older mistake.** When an older plugin started the daemon while a newer plugin had work, the two replaced each
other without end. The daemon that gives way now starts the newer one itself.

**The security review of all of Tack found nothing critical, six serious faults and seven minor ones.** All thirteen are fixed. The serious ones:

- A trusted project could hold a link to a device, which stopped all rules or used up the memory.
- `NAME.before upgrade` overwrote the only version that worked.
- `tack build` on someone's repository could delete folders outside it. All its work is now done in `~/.tack/build`, and only the
  finished program goes into the repository.
- A Lua file's name could hold code that ran with full access.
- On Linux, an agent that was open during an upgrade broke the watches.
- After going back to an older daemon, an open agent restarted it over and over. It is now told to restart.

**The same reviewer checked these fixes and found four more serious faults and five minor ones,** two of them new with the fixes. These
are fixed too: links that a later `git pull` brings into a build folder, `NAME.before upgrade` through a linked home, rules that
did not count when the home folder could not be used, and an old daemon that stayed after an upgrade. A test for these found one
more: on Linux, an agent that was open during a rollback brought back the version that was left.

**The third check found nothing serious open, so the security review is passed.** Its five minor findings are fixed as well. Those last
fixes have tests, but the reviewer has not seen them. It did not check real SSH links, Linux on x86_64, a power cut, or a full disk during an upgrade.

**It took 98 lines, and the fixes 86.** Tack is then 3,327 lines.

### Publishing a plugin

```bash
tack release sourcefed       # on a Mac, with lld from Homebrew
```

- **It makes four archives and their checksums in `sourcefed/build`,** for macOS and Linux, each on arm64 and x86_64. It publishes nothing itself, and
  ends with the `gh` command that would.
- **It needs a Mac,** since programs for macOS cannot be made anywhere else. The first release fetches 6 MB from Debian's archive, which Linux
  programs are linked with. Each file has a fixed checksum, and a wrong one stops the release.
- **All archives are of the same version.** They are put in place only once all four are made, after the old ones are removed. A release that
  fails at that point leaves no checksums.
- **The `gh` command names each file by its full path,** since a repository can bring an archive of its own that looks like ours. Do not run
  git inside `build`: a repository can put files there that make it look like one of its own, with programs to run.
- **The folder's path cannot have `#`, `*`, `?`, `[`, `\` or invisible characters in it,** or the command could name other files. `gh` looks for
  wildcards itself, quoted or not.
- **Programs run on older processors too.** Blood normally builds for x86-64 with AVX2 and for arm64 from 2018 on, where a Raspberry Pi 4 falls short.
  Releases use `BLOOD_CPU=generic`, as Blood does for its own tools for older computers.
- **Blood has no release tool that we could use instead.** Its "Release a tool" workflow is only for the tools in its own repository. Its
  `setup-blood` action, which installs the compiler in GitHub Actions, is of use once releases run there.
- **Tack now uses Blood 0.0.25.** With 0.0.22, programs for Intel Macs could not read files. Authors can have an older or a newer Blood; it
  fetches this version by itself.

| The released files, run on | Result                                                                                      |
| -------------------------- | ------------------------------------------------------------------------------------------- |
| Linux arm64                | The five suites that need no compiler pass                                                  |
| Linux x86_64, emulated     | The same five pass                                                                          |
| Older processors, emulated | Files, Sourcefed and Chauffeur start and answer on a Raspberry Pi 4's and a 2008 Intel's    |
| macOS arm64                | The same five pass                                                                          |
| Intel Mac, under Rosetta   | The same five pass. Blood itself does not test Intel Macs, and neither did we on a real one |

**It took 48 lines.** Tack is now 3,375 lines.

### The real agents on Linux

The released programs ran in the same versions of the agents as on macOS, with the scripted model.

| Agent                        | Linux arm64 | Linux x86_64, emulated                                                       |
| ---------------------------- | ----------- | ---------------------------------------------------------------------------- |
| Claude Code, OpenCode and Pi | All pass    | All pass                                                                     |
| Codex                        | All pass    | Passes without Codex's sandbox, except `on_ask`, which nothing sets off then |
| An event wakes OpenCode      | Passes      | Passes                                                                       |

- **Codex's sandbox does not run in Docker as it comes,** with or without Tack. It has to be allowed to create namespaces
  (`--security-opt seccomp=unconfined`). Emulation lacks a system call that it needs.
- **Nothing in the plugins had to change.** `tack build` said that Blood was not installed when it was, but could not start. It now shows why.

### The review of these changes

**A new reviewer found nothing critical, two serious faults and four minor ones.** All six are fixed:

- **Serious:** the `gh` command that `tack release` printed could publish an archive that a repository brought along, or run a folder's name as code.
- **Serious:** a Tack home that another user had made could say which projects you trust. `test/owner.py` checks this. It needs root, so
  run it in a container.
- **Minor:** a first release that was killed could spoil what later ones are linked with, a failed one could leave archives of two versions,
  archives held an attribute that macOS adds, and an upload just under 64 KB over a slow link was given up on too early.

**The reviewer checked the fixes and found one more serious fault, which they had brought in:** the printed command led into `build`, where a
repository's own files could make git run its code. The command now gives full paths instead. Its
third check found that a wildcard in a folder's name could still name a stranger's files. Such folders are now refused.

**Everything on the list before Blood can replace Rust is done.** Not tried: a real Intel Mac, a real x86_64 Linux computer, and a real model.

## After that

| Step                    | A person can                                                                    | Gate                                                                |
| ----------------------- | ------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| 4. Every agent          | Use one plugin in Claude Code, OpenCode, Codex and Pi, with all of Rust's hooks | Rust's hook tests pass in all four                                  |
| 5. Safe to replace Rust | Upgrade, trace an event, and go back if needed                                  | Security review with nothing serious open, and a practised rollback |

## How big it gets

Each estimate comes from similar code that already exists. Step 1 took 60% more than estimated, step 2 took 10% less and step 3
took 79% more, so the last column is the likelier one.

| Step             | What is added | Added | Removed | If 60% too low |
| ---------------- | ------------- | ----: | ------: | -------------: |
| Now, with step 5 |               | 3,375 |         |          3,375 |

- **It is under the budget of 4,400 lines.**
- **Step 4 took about 515 lines:** rules 150, Codex 73, Pi and the other hooks 215, fixes 76.
- **Not included:** sending traces to an outside service, any secret store besides token files, and the parts of today's
  Sourcefed and Chauffeur that no step names.

## Decided by Steven, 26 Dec 2026

An author chooses no daemon or the shared one. This replaces the earlier decision that they could also have their own.

## Defaults to use unless Steven objects

- **Lua comes first.** Python and TypeScript are added as parts when a real plugin needs them.

None of these affects step 1's design:

1. **After a restart of the computer, watches resume when the first plugin runs.** Starting at login is an option.
2. **If the model cannot answer, the event is still delivered,** with a warning. Built this way in step 2.
3. **If an agent cannot be woken, the event waits for its next turn,** and `install` says so for that agent.

## Known limits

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
- Released programs are not signed by Apple. One downloaded in a browser is stopped by macOS; one fetched with `curl` or `gh` runs. They
  need macOS 15 or later.
- `tack release` is for plugins. `tack` itself still has to be built from this repository, with `build.sh`.
- `tack build` leaves the archives of an earlier release where they are, so run `tack release` again before publishing.
- An event is kept once for each id. A source has to give the same thing the same id each time.
- A line that makes a script fail stays first in the queue, and the error is shown. Dropping it silently would lose an event.
- One message holds at most 4 MB. Events keep their ids forever.
- A script that is a symlink is followed, since people link their own settings. A project has to be trusted either way.
- Trust belongs to a folder's path. Another repository put there later is trusted too, and `trust` says so.
- `tack build` keeps a work folder for each plugin in `~/.tack/build`, and nothing removes old ones.
- A workspace on another machine has to send or take at least 256 KB a minute, or finish within one. After a large
  upload it has a minute to start its answer.
- After going back to an older version, an agent that was open may have to be restarted. Its watches go on meanwhile.
- Events reach OpenCode only. A watch made in Claude Code or a terminal keeps its events in the list, and says so.
- What a rule hands to `ctx.judge` goes to the model as it is. Today's Chauffeur removes secrets first; this one does not yet.
- Events for a session that was deleted stay `waiting` for a week, since the session may belong to another copy of OpenCode.
- `sourcefed watching` shows what is wrong with a watch, but not when it polls next or whether it has polled yet.
- A new rule with a mistake in it refuses every tool call until a person fixes it, since it never had a working version.
- What a Lua file prints is not shown anywhere.
- When a rule fails after a call, Claude Code shows it. OpenCode only writes it to its log, since a notice needs a second kind of plugin.
- A rule that only computes can take about 10 seconds before it is stopped.
- The last working version of a trusted project's rules is saved for each folder an agent works in, and stays after that folder is gone.
- Someone who can reach the webhook port can still slow it by opening connections again and again. Polling goes on meanwhile.
- A watch's name belongs to the session that made it. Another session has to use another name, or `unwatch` it first.
- A large backlog moves at about 33 events a second, mostly the cost of saving each step safely.
- After a failed save, `bsqlite` must be closed and reopened, and the save may have happened. Ids make trying again safe.
