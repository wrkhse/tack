# What moving to Blood changes in S4, S5 and S6

**Status:** draft for Steven's review, 26 Dec 2026. Compares issues [#184](https://github.com/wrkhse/tack/issues/184),
[#185](https://github.com/wrkhse/tack/issues/185) and [#186](https://github.com/wrkhse/tack/issues/186) with what the
[proof](RFC.md) built. Nothing has been posted to the issues.

## In short

- **S4 gets much smaller.** One shared daemon removes the sockets, registry and proxy between plugins.
- **S5 gets smaller.** The host keeps the documents and tokens, in one place each.
- **S6 is about half built.** The judge, the shipped layer and merged config are left.
- **S2 and S3 come back.** Rust ships every hook in four harnesses, and telemetry. Blood has two hooks in two
  harnesses, and no telemetry. That gap has to close before Blood can replace Rust, so it comes first.

## What is different underneath

| Rust plan                                       | Blood proof                                         | Effect                                             |
| ----------------------------------------------- | --------------------------------------------------- | -------------------------------------------------- |
| Each plugin is a program with its own daemon    | One Tack daemon runs every plugin as Wasm           | Plugins call each other inside one process         |
| A plugin's process stays up                     | Each call gets a fresh Wasm instance                | A plugin remembers nothing; the host must store it |
| The user grants folders, hosts and secrets      | A plugin declares what it reaches; nothing to grant | No `grant` command, no asking, no `asked` rows     |
| Luau, with types written by `gen`               | Lua 5.1, without types                              | `gen` goes; mistakes show when a script runs       |
| Files from the plugin, the user and the project | Files from the user and trusted projects            | A plugin cannot ship default rules yet             |

## S4: daemons and hooks across plugins

| Step in #184                       | In Blood                                                                                           | State     |
| ---------------------------------- | -------------------------------------------------------------------------------------------------- | --------- |
| 1. Tasks that restart with backoff | Only sources run by themselves, and they do back off. A plugin cannot                              | Partly    |
| 1. Deadline, cancel, test clock    | Calls have a work limit. No cancel signal or test clock                                            | Partly    |
| 2. Shared daemon                   | Done, with one call at a time in a workspace. No limit per caller                                  | Mostly    |
| 3. `--service`                     | `tack start` and `tack stop`, on launchd and systemd                                               | Done      |
| 3. A span per task                 | No spans at all; only the audit log                                                                | Not built |
| 4. Egress proxy, `cx.http`         | Sources reach listed hosts through `curl`. Plugins have no HTTP                                    | Partly    |
| 5. Asking for a grant              | **Drop.** Goes against the decision that nothing is approved                                       | Dropped   |
| 6. Hooks across plugins            | A call inside the daemon. **Drop** the sockets, the registry folder and `traceparent` between them | Not built |
| 7. `ntfy-notify`                   | Needs the `Idle` and `Ask` hooks, and HTTP for plugins                                             | Not built |
| 8. `opencode-agents`               | Needs session actions: start, send and stop                                                        | Not built |

**Decided:** a plugin may keep running in the background, so Tack has to supervise, limit and restart it. How is open:
today every call gets a fresh instance with a fixed amount of work.

## S5: store and secrets

| Part of #185                           | In Blood                                                                         | State     |
| -------------------------------------- | -------------------------------------------------------------------------------- | --------- |
| `cx.store`, typed documents            | The host saves monitors in one file. Plugins have no store, and need one         | Partly    |
| SQLite, Postgres, D1, libSQL, JSONL    | **Drop** all but one backend until somebody needs a second                       | Not built |
| Migrations, `export`, `import`         | Still needed                                                                     | Not built |
| Open: several documents in one commit? | **Yes.** Saving the cursor and its events together is why 400 kills lost nothing | Shown     |
| A plugin never sees a secret           | Shown for sources: `curl` reads the token's file itself                          | Partly    |
| Keychain, 1Password, environment       | Token files only. **Propose** Keychain on macOS and files elsewhere              | Not built |
| A secret is granted by name            | **Change:** a token belongs to a host, so no source can send it anywhere else    | Shown     |
| Secrets that refresh, such as OAuth    | Not looked at                                                                    | Not built |
| YAML and TOML config                   | JSON only. Not checked whether Blood has parsers for the others                  | Not built |

## S6: scripts, layers and trust

| Part of #186                          | In Blood                                                             | State     |
| ------------------------------------- | -------------------------------------------------------------------- | --------- |
| A saved script counts at the next use | Done for rules and sources                                           | Done      |
| A broken save keeps the last version  | Done for rules. A broken source fails its polls until it is fixed    | Partly    |
| The strictest verdict wins            | Before a call, any refusal wins. No drop, rewrite or annotate        | Partly    |
| A plugin's own shipped files          | Not built. Chauffeur needs it to ship its rules                      | Not built |
| Config merged key by key              | Not built                                                            | Not built |
| Project scripts replace by path       | **Changed:** they only add, so a project cannot switch off your rule | Done      |
| A changed project file asks again     | **Changed:** trust covers later changes                              | Decided   |
| Rules reach a judge                   | Not designed. The largest open question                              | Not built |
| `gen`, typed declarations             | **Drop**, with Luau                                                  | Dropped   |

## Where sources belong

The proof put sources in Tack's own daemon, to show they carry over. They should move out: Sourcefed decides how a
source works, including `emit`. Tack would then offer any plugin the four things sources used:

1. running a Lua file with limits, and with functions the plugin adds,
2. HTTP to listed hosts, with the token added by the host,
3. a store that saves several documents at once,
4. waking the plugin on a timer.

Sourcefed and Chauffeur would both be built on these. Not tried yet: a plugin adding its own Lua functions, which is
what `emit` and a judge both need.

## Proposed order

| Step                    | What it brings                                                                        | Gate                                                                     |
| ----------------------- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| 1. Match Rust today     | The other hooks, Codex and Pi, spans and logs                                         | Rust's own hook tests pass against Blood in all four harnesses           |
| 2. What plugins can use | HTTP, store, timers and Lua for plugins; hooks between plugins                        | Two test plugins: one drops the other's event, and state survives a kill |
| 3. Sourcefed's shape    | Sources move out of Tack into a plugin, with `emit`                                   | The 38 recorded polls and 400 kills pass again                           |
| 4. Chauffeur's shape    | The judge, shipped rules and merged config                                            | A rule with a judge step gives Chauffeur's verdict                       |
| 5. Safe to release      | The daemon in the kernel sandbox, a security review, access changes flagged on update | Nothing serious left open from the review                                |

The proof is 2,331 lines. The RFC's budget is 4,400, and it leaves out S7 to S11 and the workspaces proposal. Step 1
alone is an estimated 1,100 more (about 600 for harnesses and 500 for traces), so the budget needs a fresh look after step 1.

## Decided by Steven, 26 Dec 2026

1. **The Rust plan is not the template.** The next steps are to be rethought from what Tack is for, without carrying
   over Rust's way of doing things. The proposed order above is input to that, not the plan.
2. **A plugin may keep running in the background.** This replaces the proposal under S4 that the daemon only wakes it.
3. **Sourcefed owns sources,** as a plugin on Tack.
