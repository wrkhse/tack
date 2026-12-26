# RFC: Tack in Blood

**Status:** draft, 26 Dec 2026. A proof of concept: it shows that Tack and the tools around it can be carried over, and settles no final API. Tested on Blood 0.0.22 on macOS; the native sandbox was also tried on Linux. Nothing here has been published or merged.

## Proposal

Build Tack again in Blood as an SDK. Authors write a plugin in Blood, the build turns it into Wasm, and Tack's own host runs it. Files a person
edits (rules, sources and their config) stay outside the program and take effect on the next use after a save.

**Steven decided on 26 Dec 2026 to move Tack to Blood.** The work stays on the `blood` branch, and Rust stays the shipping
version until the branch can replace it. Blood is pre-alpha, so the stop conditions below still hold. [PLAN.md](PLAN.md)
compares S4 to S6 with the proof, and [NEXT.md](NEXT.md) proposes what to build next.

## Decided

| Question                 | Decision                                                                                                                                                                        | By     |
| ------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------ |
| Shape of a plugin        | Authors write Blood; the build turns it into Wasm without them needing to know, and Tack supplies the host that runs it. Replaces "one self-contained program, no generic host" | Steven |
| Defining tools           | One enum, one variant per tool; the compiler derives schemas, CLI and MCP                                                                                                       | Steven |
| What hot reloads         | Rules, sources and config; never compiled code                                                                                                                                  | Steven |
| Rule and source language | Lua 5.1, on Blood's own interpreter; replaces Luau                                                                                                                              | Steven |
| Access                   | The plugin declares what it reaches; no saved grants and no approval step                                                                                                       | Steven |
| Where things are         | Plugins use roles such as "workspace"; the host connects each to a local folder or another machine                                                                              | Steven |
| Containment              | Wasm, run by Tack's own host. Runtime: Wasmtime 48 (long-term support)                                                                                                          | Steven |
| Kernel sandbox           | Only around programs a plugin starts, such as git                                                                                                                               | Steven |
| Showing access           | Show it at install and flag an update that asks for more; nothing to approve                                                                                                    | Steven |
| Symlinks in a workspace  | All refused for now                                                                                                                                                             | Steven |
| HTTP                     | Run the system `curl` for now, behind one small interface so it can be replaced                                                                                                 | Steven |
| Shared daemon            | One small daemon: declarations, workspace connections and the audit log. Reverses "never shared" in `architecture.md`                                                           | Steven |

## Design

```mermaid
flowchart LR
    H[Harness] -->|MCP, CLI or hook line| P[plugin program]
    P -->|workspace calls| D[local folder or another machine]
    P -->|each reach| J[audit log]
    P -->|each hook| R[rules/*.lua]
    P -->|when due| L[sources/*.lua] -->|http_get| P
    P -->|curl, token added here| O[outside service]
```

**Tools.** `tack.plugin<Files>("filesystem")` is the whole entry point. A plugin's
logic runs in process and can call only `tack.Workspace`, because its signature names nothing else. A missing description or access level does not compile.

**Workspaces.** A local workspace is a folder held open; each part of a path is opened beneath it, never through a
symlink. A remote one carries the same calls over a command's streams, such as `ssh`, which also does the
authentication. Every reach is written to the audit log before the plugin sees the result, and a call fails if it
cannot be.

**Starting the daemon.** `tack start` registers the daemon with launchd or systemd, and `tack install` does so when
nothing answers. The system owns the socket and keeps the daemon running from login, so monitors are polled without a
call. The daemon is never an agent's child and never sees an agent's environment. `tack start` again picks up new plugins; `tack stop` undoes it. After a crash
launchd may hold the next call for ten seconds. Without launchd or systemd, run `tack serve`.
Not tested: macOS should ask the user once before the daemon may read Documents, Desktop or Downloads, and may ask
again after each new build that is not signed.

**Agents.** `tack install AGENT PLUGIN` writes one file and prints what the plugin reaches; `--remove` deletes it.
Claude Code starts `tack mcp PLUGIN`. OpenCode gets a small script that calls the daemon's socket directly, so it
needs no process per session. Each reach in the audit log carries the agent's own session and call ids. The caller
supplies those ids: they explain a log line and grant nothing. A file Tack did not write is never replaced or removed.

**Wasm host.** The pattern follows Isocast, a Rust app from the organisation behind Blood, which runs its
plugin audio filters in Wasmtime: no WASI, a 64 MB memory cap and a work limit per call. Compiled plugins stay in memory
and are never written to disk, so nobody can swap the native code. Tack also uses a fresh instance for each call. The
cost is compiling each plugin once per daemon start (160 ms in the trial). Blood itself recommends no Wasm runtime.

**Sandbox.** The kernel sandbox stays as a package for programs a plugin starts. No plugin can start one yet.

**Rules.** A rule is one Lua file in `~/.tack/rules`; helpers go in `~/.tack/rules/lib`. `tack install AGENT rules`
connects them, and a save counts at the next call.

```lua
cooldown = 120   -- seconds before one session hears the same words again

function tool_before(call)   -- the text refuses the call
  if call.input.command == "git push --force" then return "Ask before a force push." end
end

function tool_after(call)    -- the text is told to the agent
end
```

- Before a call, rules run in name order until one refuses. After it, all run and their texts are joined.
- A rule that fails before a call refuses it. One that fails after a call is only reported in the daemon's log.
- A broken save keeps the last version that worked.
- When the daemon is down or slow, calls go on: rules guide the agent and are not a security boundary.
- A project's own `.tack/rules` count only after `tack trust` there. They add rules and never replace yours.
  Trust covers later changes to them too, so it means trusting whoever can change the project.
- An error names the file but not the line; Blood's interpreter does not give one.
- Rules on outside events, which may also drop one, come with the sources in stage 4.

**Sources.** A source is one function:

```lua
function poll(input, cursor, now)
  local reply = http("https://api.example.com/items", {})
  return { cursor = reply.json.latest, events = {} }   -- or { wait = seconds }
end
```

A monitor is a source with its input: `tack watch NAME SOURCE INPUT`, `tack watching`, `tack unwatch NAME`. `tack try` runs
one poll by hand. Events go to `~/.tack/events.jsonl`; nothing brings them to an agent yet.

Steven said on 26 Dec 2026 that Sourcefed sources should be given an `emit` function and be free to poll, or not, as
they like. The proof does not do that: the daemon calls `poll` on a timer and the source returns its events.
`emit` could be one more function the host gives to Lua, like `http`. Left for Sourcefed's own design:

- When an emitted event is saved. Here events and the cursor are saved together, which is why a crash loses none.
- How a source that keeps running is limited. Here a poll has a fixed number of steps and holds one of four pollers.

- The source never sees a token. `~/.tack/sources.json`, which only a person edits, names the hosts and programs it may
  reach and the token file for each.
- Events and the new cursor are saved together before delivery. After a crash, events may repeat with the same
  ids, but none are lost.
- A failed poll keeps its cursor and retries later, waiting longer each time, up to an hour.
- Monitors of one source take turns, and a rate limit holds all of them. Different sources are polled side by side.
- Editing a monitor starts it afresh. Editing a source applies at its next poll.

## Evidence

| Claim                                                                                                       | Result                                                                                                                                                                                                                  |
| ----------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Tools behave like today's plugin                                                                            | Passes the comparison, symlink, traversal, denial and timeout checks                                                                                                                                                    |
| One read over MCP, including start-up                                                                       | 12.7 ms                                                                                                                                                                                                                 |
| Rules per hook                                                                                              | 0.1 ms with 2 rules, 1.7 ms with 64                                                                                                                                                                                     |
| Sourcefed's recorded GitHub issue polls                                                                     | All 5 cases match: same requests, events and cursors                                                                                                                                                                    |
| Stage 4: all seven polling sources in Lua, macOS arm64 and Linux arm64                                      | All 38 recorded polls match: same requests, events, cursors and errors (`test/sources.py`)                                                                                                                              |
| Monitors in the daemon, same two systems (`test/watch.py`)                                                  | Four 1 s sources finished together in under 2 s; 18 hostile or broken sources refused with the daemon still up; after 400 kills, 2 events repeated on macOS, 1 on Linux, none lost                                      |
| Real GitHub, no token                                                                                       | 305 issues on the first poll, no repeats on the second                                                                                                                                                                  |
| Hostile sources                                                                                             | Other hosts, plain http, files, header tricks and endless loops all refused                                                                                                                                             |
| Native sandbox, reads only                                                                                  | Outside files refused on macOS and Linux arm64; `..` and symlink escapes refused on Linux                                                                                                                               |
| Blood's own HTTPS                                                                                           | Reached GitHub, npm, Atlassian and Slack; refused expired, wrong-host and unknown-issuer certificates                                                                                                                   |
| Declared workspaces: local, remote process, 16 escape attempts, 3,000 reads during a folder swap            | No leaks on macOS arm64, Linux arm64, and Linux x86_64 on 5.15, 6.1 and 6.6                                                                                                                                             |
| A plugin that asks for, uses or provides the real file system                                               | Does not compile (`native/boundary.py`)                                                                                                                                                                                 |
| Wasm trial with WAMR 2.4.6, macOS and Linux arm64                                                           | Host and runtime 283 KB on macOS, 398 KB static on Linux; one read in a fresh instance 0.07 ms and 0.04 ms; file checks pass, no leaks in 3,000 swaps                                                                   |
| Hostile Wasm modules                                                                                        | Asking for `system`: refused at load. Crash: host survives. Endless loop: stopped after about 4 s by an instruction limit. Memory: stopped at the 64 MB cap                                                             |
| Wasm trial with Wasmtime 48.0.12 (long-term support), same test code; macOS arm64 and emulated Linux x86_64 | Host 4.2 MB and 6.4 MB with its compiler, 0.8 MB and 1.0 MB without; one read in a fresh instance about 0.04 ms; the same file and hostile-module checks pass. 52.0.1 also passes, including on Linux arm64             |
| Wasmtime load time for the 0.5 MB test plugin                                                               | Compiled at load: 160 ms on macOS, about 405 ms on emulated Linux. Compiled in advance: 0.2 ms and about 9 ms                                                                                                           |
| Critical and high advisories in 2026                                                                        | Wasmtime 14, WAMR 8. In the parts Tack would use: Wasmtime 7, five of them critical compiler bugs; WAMR up to 2, one critical. All 9 are fixed in the versions tested                                                   |
| Stage 1 gate, with the shared daemon and Wasm plugins                                                       | All pass on macOS arm64, Linux arm64 and emulated Linux x86_64: two plugins in two workspaces, 160 reaches all logged; 12 hostile plugins contained and 10 broken ones left out; the daemon stayed up                   |
| Stage 2 gate, in Claude Code 2.1.358 and OpenCode 2.6.7 on macOS arm64, with a scripted model               | Both pass: installed, wrote a file through the plugin, the log named the agent's session and call, removed. On Linux arm64 and emulated x86_64 only the files `install` writes and removes were checked, not the agents |
| Stage 3 gate: nine of Chauffeur's rules in Lua, on macOS arm64 and Linux arm64                              | Same verdict as Chauffeur on 108 of its own test cases and 26,297 recorded tool calls; about 1 ms per call, 41 ms at worst. Two rules broken on purpose were both caught                                                |
| Rules in Claude Code and OpenCode on macOS arm64, with a scripted model                                     | Both: a rule refused a command before it ran, another's words reached the model after a command, and commands still ran with the daemon stopped                                                                         |
| Hostile rules                                                                                               | Endless loop, memory, recursion, slow pattern, files and `os.execute`: each refused the call before it, or was ignored after it, and the daemon stayed up                                                               |
| Found by these checks and fixed                                                                             | A trap in an asynchronous import aborted the whole daemon, against Wasmtime's own docs. Without a lock per workspace, simultaneous changes to one file lost about 230 of 240                                            |
| Stage 1 gate, before grants were replaced                                                                   | All pass: macOS arm64; Linux arm64 on 5.15, 6.1 and 7.2; Linux x86_64 on 5.15, 6.1 and 6.6                                                                                                                              |
| Rust's own 8 sandbox tests against the Blood sandbox                                                        | 8 of 8 on macOS and Linux arm64                                                                                                                                                                                         |
| Rules written in Blood                                                                                      | About 850 ms after an edit, then 10-18 ms per call                                                                                                                                                                      |
| Edit to verified write, Phase 2                                                                             | 283 ms with a Blood worker, 244 ms with a Rust worker, 1,128 ms for the original                                                                                                                                        |

The last row matters: most of that gain came from the simpler design, not from Blood. Rust with the same design
was slightly faster to iterate on.

## Size

Non-blank, non-comment production lines. "Built" is measured; "budget" is an estimate.

| Part                                                         |     Built |    Budget |
| ------------------------------------------------------------ | --------: | --------: |
| Tools, CLI, MCP, workspaces, audit, shared daemon, Wasm host |     1,353 |     1,000 |
| Sandbox for started programs                                 |       256 |       400 |
| Rules and reload                                             |       112 |       250 |
| Sources, HTTP, cursors, delivery                             |       393 |       400 |
| Project trust                                                |        22 |       250 |
| Four harness adapters (two built), with install              |       195 |       800 |
| Traces and export                                            |         0 |       500 |
| Tasks, judge, actions                                        |         0 |       800 |
| **Total**                                                    | **2,331** | **4,400** |

Today's Rust crates are about 11,900 lines and cover much more than these 2,331. The seven sources add 771 lines of Lua, which are not counted above. The GitHub issues source is 139 lines
of Lua against 359 in the matching TypeScript files. Those counts are close but not equal: the Lua handles
rate limits itself, and does not have the TypeScript's webhook matching or shared rate limiter.

## Left out on purpose

- JavaScript and Python rules, and the generic runtime interface: one language is enough until it isn't.
- Rules written in Blood: slower to apply, and every user would need the 223 MB compiler.
- Blood's own HTTPS, for now: its authors say not to use its TLS in production, it appears to support only TLS 1.3,
  and it ignored `SSL_CERT_FILE`.
- Signing and Tack's own UI templates.
- Sharing hooks between plugins through a registry. A plugin loads rules for its own hooks first.

## Stages

Each stage ends with its gate. Failing one stops the branch until the cause is understood.

1. **Tools, workspaces and the program sandbox.** Done on Linux and macOS. Then the Wasm trial and the small shared
   daemon. Gate: one daemon serves two plugins, and its log shows every reach of both. **Passed 25 Dec 2026.**
2. **Claude Code and OpenCode adapters.** Gate: `install` and `--remove` work in the real harnesses, and call
   attribution survives. **Passed 25 Dec 2026.** `_meta["tack/call"]` itself is gone: OpenCode sends the ids to the
   daemon, and Claude Code sends its own. Hooks come with the rules in stage 3. The system starts
   the daemon: `test/service.py` passes with launchd on macOS and systemd 257 on Linux arm64. Still open: an update that
   asks for more is not flagged yet.
3. **Chauffeur's rules.** Gate: a chosen set of real rules, ported to Lua, gives the same verdicts as Chauffeur.
   Includes the judge and project trust. **Passed 26 Dec 2026 except the judge**, which is not designed yet: nothing
   says how a Lua rule asks a model a question. The nine ported rules decide in code; Chauffeur's rules with a judge
   step, such as `docs-before-source`, wait for it. Steven
   chose on 26 Dec 2026 to do stage 4 first and design the judge after it.
4. **Sourcefed's sources.** Gate: all 38 recorded polling fixtures pass and sources poll side by side.
   **Passed 26 Dec 2026** on macOS and Linux arm64; Linux x86_64 was not run. Polling only: the 8 webhook fixtures, and
   the `slack-mentions` and `timer` sources, are not covered. The planned week beside the running Sourcefed was dropped,
   as this is a proof of concept, so no source has run against Steven's real monitors.
5. **Codex and Pi adapters, traces.** Gate: feature match with the shipping Rust version.

## Stop if

- The SDK passes 6,000 lines before stage 5.
- A Blood upgrade takes more work to absorb than the stage in progress, twice.
- A compiler bug silently produces wrong behaviour in the grant or sandbox path.
- Linux cannot pass the sandbox checks, even with `tack-exec`.

If any of these happens, keep the design and build it in Rust. The design is where most of the gain is.

## Risks

- **Blood is pre-alpha.** No compatibility before 1.0, and upstream lists gaps in its ownership checker. Pin the
  compiler. Plugins now run as Wasm, but the daemon that checks every reach is Blood, so a compiler bug there could
  still become an escape.
- **Wasmtime needs prompt updates.** Its compiler had critical bugs in 2026. Stay on the long-term version, cap plugin
  size, and run the host inside the kernel sandbox (not done yet: until then, run only plugins you trust). Isocast's signed macOS app also needs the
  `allow-unsigned-executable-memory` entitlement for it, so Tack may too.
- **We own the sandbox code.** Today the Rust `nono` library writes the policies. A mistake in ours could grant too
  much, so it needs hostile tests and a security review before release.
- **The Lua package is marked early.** Its limits held in every test, but it has not had a security review.
- **Lua drops Luau's types.** Chauffeur's scripts need porting. Errors appear when a rule runs, not in the editor.
- **More memory to compile.** Fresh builds used more than Rust in Phases 0 and 2.
- **No formatter.** `blood fmt` is not implemented in 0.0.22.

## Agreed on 25 Dec 2026

- Start a local `blood` branch with the native sandbox. Nothing is pushed yet.
- Target 4,400 lines, and stop to rethink past 6,000 before stage 5.
- Require `curl` 8.3 or newer. Debian 12 users need a newer one than their default.
