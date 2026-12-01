# Source SDK: a source stall behind tack's framed hook

**Status: In progress.** Slice 1, the `tack.needs` namespace and the build audit
by name, is in review in wrkhse/tack#175. The poll hook, source context, http
grants and bounds are planned.

## You can

Name each capability a plugin uses as `tack.needs.<name>`.
`needs = { tack.needs.sdk }` builds and carries the wire name `sdk`;
`needs = { tack.needs.htp }` fails, naming `htp`.

With the whole SDK, run a GitHub issues source as a Luau stall. A due poll
reads issues and emits an event such as
`item.matched:wrkhse/tack#23:2026-11-28T12:00:00Z`.

## The path of a poll

```mermaid
flowchart LR
    Engine["sourcefed PollEngine"] -->|"due poll"| Tack["tack daemon"]
    Tack -->|"poll hook"| Barn["barn source stall"]
    Barn -->|"granted request"| GitHub["GitHub"]
    GitHub -->|"issues"| Barn
    Barn -->|"poll reply"| Relay["tack daemon reply"]
    Relay -->|"events and state"| Core["sourcefed core"]
    Core -->|"each event"| Hook["eventBefore hook"]
    Hook -->|"kept event"| Store["store.commit"]
```

## What it builds

This page defines the `poll` hook, `on.poll`, `ctx.emit`, `ctx.state`,
`ctx.input`, `ctx.http` and a `Reply::Poll` carrying `events` and `state`.

### 1. Framed poll hook

sourcefed's PollEngine calls a `poll` hook using `FramedEventBefore`'s
client. tack registers `poll` in its closed hook registry
and dispatches it to the source stall over the existing one-line socket.
tack launches barn; sourcefed passes no stall names to the loader and never
launches barn. sourcefed adds a poll entry point to the same client in
`rust/crates/core/src/event_before_framed.rs`; there is no new client file
or tack-client crate.

Files: `crates/protocol/src/wire.rs`, `crates/daemon/src/stall.rs`,
`rust/crates/core/src/event_before_framed.rs` in sourcefed.

Poll request:

```rust
let request = Request::Hook {
    id: 7,
    version: PROTOCOL_VERSION,
    hook: "poll".into(),
    call: ToolCall {
        tool: "sourcefed".into(),
        name: "github-issues".into(),
        input: json!({ "config": { "repo": "wrkhse/tack" }, "cursor": null }),
        session_id: None,
    },
    _meta: None,
};

let frame = encode_line(&request)?;
```

The protocol uses one NDJSON line, version 1 and a 1 MiB frame cap.
`Request` and `Reply` are non-exhaustive; downstream matches use a wildcard.

**Verified by** protocol and real-stall tests that assert exact poll dispatch,
reply identity, unknown-hook refusal and malformed-frame refusal.

### 2. Source context: poll trigger, ctx.input, ctx.state, ctx.emit

`on.poll` receives bounded framed input in `ctx.input`, including source
config and the due cursor. sourcefed's store owns state and cursor alongside
the pending queue and passes them on each poll; the stall keeps nothing
between polls. The store's cursor in `ctx.input` is the only cursor used to
choose items to poll. `ctx.state.cursor` is a copy for the handler and does
not advance the store. The only state leaving the stall is `state` on the
poll reply; the store commits it with the events, so a crash replays them
without skipping.
The cursor is bounded by sourcefed's `MAX_POSITION_LEN`.
`ctx.emit` accepts one bounded event with `id`, `kind`, `subject`,
`summary?`, `at`, `author?` and `body?`.

Files: `crates/sdk/tack.d.luau`, `crates/sdk/src/lib.rs`;
sourcefed's `docs/source-plugins/p4-github-issues-source.md`.

Source handler:

```luau
return {
    name = "github-issues",
    needs = { tack.needs.sdk, tack.needs.http },
    on = {
        poll = function(ctx)
            local repo = ctx.input.config.repo
            local cursor = ctx.input.cursor

            for _, issue in ctx.http.get(
                "https://api.github.com/repos/wrkhse/tack/issues", {
                repo = repo,
                cursor = cursor,
            }) do
                ctx.emit({
                    id = "item.matched:" .. repo .. "#"
                        .. tostring(issue.number) .. ":" .. issue.at,
                    kind = "item.matched",
                    subject = { repo = repo, number = issue.number },
                    summary = issue.title,
                    at = issue.at,
                    author = issue.user.login,
                })
            end

            return { state = ctx.state }
        end,
    },
}
```

The GitHub source uses IDs `item.matched:<repo>#<number>:<at>` and
`issue.comment:<repo>#<number>:<commentId>`; comments carry `body`.
The SDK declarations are emitted only for a plugin declaring
`tack.needs.sdk`.

#### The `tack` SDK module

The SDK is a global module named `tack`. A plugin names each capability it
calls as `tack.needs.<name>`, as in
`needs = { tack.needs.sdk, tack.needs.http }`. The wire form carries the flat
names (`sdk`, `http`). The build audit refuses a declared need the global SDK
module does not export and names the offender. `crates/sdk/tack.d.luau` is the
single authority for exported names; the CLI holds no hardcoded supported list.
The module exports `sdk`, `sandbox`, `daemon` and `opencode`; part 3 adds
`http` with its grants.

**Verified by** SDK declaration and real-stall tests that assert exact emitted
events and returned state across polls, including the cursor bound.

### 3. Grants for the http capability

A plugin declares `tack.needs.http` and the host grants exact hosts per source.
A request passes only with both the declared need and the exact host grant.
The default is deny, with no wildcards, prefixes or case folding. This applies
tack#125's declared-needs intersection with host grants to barn's
`net.request` and `network_hosts` seam. Identity comes from the launched
plugin, never from a frame.

Files: `crates/daemon/src/grants.rs`, `crates/daemon/src/control.rs`,
`crates/sdk/tack.d.luau`.

Grant and call:

```json
{ "grants": { "github-issues": { "http": { "hosts": ["api.github.com"] } } } }
```

```luau
local issues = ctx.http.get("https://api.github.com/repos/wrkhse/tack/issues")
```

**Credentials.** The host holds the token; `ctx.http` attaches it
only for the granted host. Luau never sees the token, and it never appears in
frames or logs. barn's host configuration places the credential alongside the
`network_hosts` grant, with `NetAuth` naming the secret, such as
`github-token`, and its scheme. The owner sets real secrets; this page names
the mechanism.

The build audit is developer feedback, not a security boundary: aliases,
computed keys, concatenation, `pairs(ctx)` and dynamic require can bypass
its literal control-call checks. The daemon refuses unauthorized calls.

**Verified by** real-stall tests that assert exact outcomes for a declared
need and exact host grant, each missing half, case changes and wildcard hosts.

### 4. Bounds and proofs

One deadline covers connect, write, read and decode. Each poll returns one
reply. There is no retry inside the VM. The sandbox retains depth 16, 1024
entries and 1 MiB modules; its configurable memory ceiling has a 16 MiB
minimum floor. Synchronous capability callbacks bound their own work.

sourcefed's framed client owns the 8500 ms poll deadline. The daemon's poll
dispatch uses a separate poll budget in the barn and tack PRs; the VM takes
the minimum of that budget and its own per-call cap.

These caps refuse excess with the named reason, never silently truncate, and
leave the cursor unchanged when a poll is refused.

| Cap                    | Value         | At the cap                |
| ---------------------- | ------------- | ------------------------- |
| Events per poll        | 64            | `emit_limit`              |
| Bytes per event        | 16 KiB        | `emit_event_too_large`    |
| Emit bytes per poll    | 896 KiB       | `emit_limit`              |
| Whole `ctx.state`      | 64 KiB        | `state_limit`             |
| `ctx.state.cursor`     | 4096 bytes    | `cursor_limit`            |
| `ctx.input`            | 64 KiB        | `input_limit`             |
| HTTP requests per poll | 20            | `http_limit`              |
| HTTP request bytes     | 1 MiB         | `http_request_too_large`  |
| HTTP response bytes    | 4 MiB         | `http_response_too_large` |
| HTTP request timeout   | 2 seconds     | `http_timeout`            |
| HTTP redirects         | None followed | `http_redirect_denied`    |
| Poll deadline          | 8500 ms       | `poll_timeout`            |

64 events at 16 KiB each total 1 MiB, so the 896 KiB poll cap binds first.
With 64 KiB of state, 896 KiB of events totals 960 KiB, leaving 64 KiB of
the 1 MiB `MAX_FRAME_BYTES` reply for framing. The cursor cap matches
sourcefed's `MAX_POSITION_LEN`; the HTTP response cap matches barn's
`DEFAULT_MAX_BODY_BYTES`.

**Failed poll.** A failed poll returns `Reply::Error` with the named reason
`poll_failed:<reason>`, emits no accepted events and leaves the cursor
unchanged. sourcefed core retries a refused poll with a doubling delay up to
its existing cap. After five consecutive refusals for the same cursor, it
records `poll_refusal_deadletter:<reason>` and pauses the source in an
operator-visible named state, without advancing the cursor or dropping events.
A denied HTTP host is a named refusal, not a silent drop. An event-hook failure
after a successful poll keeps the event with a named reason, as P4 decides.

Files in barn at the pinned revision:

- `crates/barn-luau/src/sandbox/mod.rs`: 16 MiB memory floor and per-call clock.
- `crates/barn-luau/src/sandbox/errors.rs`: `MAX_DEPTH` 16, `MAX_ENTRIES`
  1024, `MAX_HANDLERS` 64 and `MAX_OUTPUT_BYTES` 8 MiB.
- `crates/barn-luau/src/sandbox/values.rs`: `MAX_NODES` 16384.
- `crates/barn-luau/src/sandbox/clock.rs`.
- `crates/barn-luau/src/sandbox/deadline.rs`.
- `crates/barn-luau/src/sandbox/capabilities.rs`.
- `crates/barn-luau/src/require.rs`: 1 MiB module cap.
- `crates/barn/src/policy.rs`: exact `network_hosts`.

Bounded reply read:

```rust
let line = read_line(&mut reader)?.ok_or("no poll reply")?;
let reply: Reply = serde_json::from_slice(&line)?;
```

**Verified by** boundary tests that assert exact results at and beyond each
limit, one reply per poll, and named deadline and oversize refusals.

## Barn changes

barn-luau looks up `invocation.hook` by name. Wired hook names include
`eventBefore` and the tool hooks; there is no poll hook. barn-stall frames
carry hook and tool requests and hook, tool and error replies; no reply shape
carries source emissions or state. There is no collecting `ctx.emit`,
host-held `ctx.state`, `ctx.http` bridge to `net.request`, or per-source
host-config grant wiring to `network_hosts`.

Each change has its own planned barn PR before the shared pin bump:

1. Dispatch the poll hook.
2. Collect `ctx.emit` events in one bounded reply and return `ctx.state`
   for the sourcefed store.
3. Bridge `ctx.http` to `net.request` with exact-host checks.
4. Wire per-source declared needs to the host grant's `network_hosts`.

These PRs are separate from chauffeur#92, where barn stays unchanged. No new
dependency is added. One barn revision serves both tack CI's proof and
sourcefed's P4 runner: tack's manifest pins it, sourcefed's runner reaches it
through tack, and the bump lands in its own PR.

## Files by repo

- tack: `crates/protocol/src/wire.rs`, `crates/sdk/tack.d.luau`,
  `crates/daemon/src/stall.rs`, `crates/daemon/src/grants.rs`,
  `.github/workflows/check.yml`.
- barn at the pinned revision: `crates/barn-luau/src/sandbox/*`,
  `crates/barn-luau/src/require.rs`, `crates/barn-stall/src/frames.rs`,
  `crates/barn/src/policy.rs`, `crates/barn/src/supervisor.rs`.
- sourcefed: `rust/crates/core/src/event_before_framed.rs`,
  `docs/source-plugins/p4-github-issues-source.md`,
  `docs/source-plugins/p3-framed-client.md`.

barn needs new code for the poll hook, the `net.request`/`network_hosts`
seam, and `ctx.http` and `ctx.emit`. Barn changes carries the owner-visible
scope.

## End to end

The proof runs a real source stall with a fixture source. CI never touches
live GitHub: a local HTTP fixture serves issue payloads under an exact
host:port grant. Grants match the authority string by exact equality,
including a named port, with no wildcard or case folding.

sourcefed sends a due poll and the reply carries the exact event and state to
sourcefed core. Core sends each event through `eventBefore` before
`store.commit`, which commits the events and state together. A missing need
or host grant yields a named refusal. Deny-on-failure belongs to tool hooks.

This matches P4's diagram in sourcefed#164, so P4's flow needs no change.
P4's blocker paragraph updates in its own PR.

CI runs formatting, clippy, workspace tests, dependency checks, mutation
shards, end-to-end and packaged smoke checks.

## Decided

The plugin runs in a barn stall through tack's SDK.

| Choice               | Decision                                                               | Basis                                                            | By    | When       |
| -------------------- | ---------------------------------------------------------------------- | ---------------------------------------------------------------- | ----- | ---------- |
| VM ownership         | barn stall via tack's SDK (chauffeur#92).                              | barn owns the sandbox.                                           | owner | 2026-11-27 |
| Drive path           | PollEngine calls tack's poll hook.                                     | sourcefed never launches barn.                                   | owner | 2026-11-29 |
| Grants               | Declared need and exact host grant required.                           | tack#125 applied to http.                                        | owner | 2026-11-29 |
| State                | Store owns cursor and state; commits with events.                      | Crash replay.                                                    | owner | 2026-11-29 |
| Cap behaviour        | Refuse with a named reason.                                            | No silent truncation.                                            | owner | 2026-11-29 |
| Poll results (Q1)    | A `Reply::Poll` carries events and state.                              | `Reply` is non-exhaustive.                                       | owner | 2026-11-29 |
| Poll scheduling (Q2) | sourcefed's PollEngine decides a poll is due.                          | The store owns scheduling.                                       | owner | 2026-11-29 |
| Contract major (Q3)  | Major 1, with declarations added additively.                           | `check_contract_major` requires an exact match.                  | owner | 2026-11-29 |
| Barn revision (Q4)   | One revision for tack CI and P4, bumped in its own PR.                 | Both paths prove the same engine.                                | owner | 2026-11-29 |
| SDK proof (Q5)       | tack CI builds barn and runs the fixture source.                       | The SDK belongs to tack.                                         | owner | 2026-11-29 |
| P4 proof (Q6)        | sourcefed CI runs tack's daemon at a pinned commit.                    | tack launches barn; sourcefed never does.                        | owner | 2026-11-29 |
| tack.needs exports   | sdk, sandbox, daemon, opencode; `tack.d.luau` is the single authority. | The existing needs keep their names; http comes with its grants. | owner | 2026-12-01 |

### Roads not taken

**Q1, poll results.** A `Reply::Poll` carries `events` and `state`.
**Rejected:** `annotate` fields: too small for an event list, and they mix a
verdict with data.

**Q2, poll scheduling.** sourcefed's `PollEngine` decides when a poll is due.
**Rejected:** a daemon timer, which moves scheduling into tack.

**Q3, contract major.** Contract major 1, with declarations added additively.
**Rejected:** major 2, which breaks `check_contract_major`'s exact match.

**Q4, barn revisions.** One revision serves tack CI's proof and sourcefed's P4
runner, bumped in its own PR.
**Rejected:** independent pins, which let each project prove a different engine.

**Q5, SDK proof.** tack CI builds barn at the pinned revision and runs the
fixture source.
**Rejected:** sourcefed CI runs the SDK proof; the SDK belongs to tack.

**Q6, P4 proof.** sourcefed CI runs tack's daemon at a pinned commit.
**Rejected:** a joint proof in chauffeur CI, because chauffeur#92 leaves barn
unchanged.
