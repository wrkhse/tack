# Sourcefed on Tack

**Status:** a design sketch, 26 Dec 2026. The code below was compiled and run, but every part of Tack it uses was a
stand-in: a daemon that prints, two canned GitHub comments, and a filter that drops bots.

## Who does what

| Sourcefed                                        | Tack                                                                |
| ------------------------------------------------ | ------------------------------------------------------------------- |
| The monitor tools agents call                    | Finding them, and making agent tools, commands and MCP from them    |
| What a source is, and which functions it gets    | Running Lua with limits, HTTP with the token added                  |
| The sources: GitHub, Jira, Slack, schedules, Yab | Saving events and each source's state, and restarting after a crash |
| How an event is worded and when it is sent       | Asking other plugins, and reaching the agent's session              |

## The path of an event

```mermaid
sequenceDiagram
    participant A as Agent
    participant S as sourcefed
    participant D as shared daemon
    participant C as chauffeur
    A->>S: monitor_create
    S->>D: save the monitor
    D->>S: work()
    S->>S: Lua source asks GitHub
    S->>D: ctx.sleep saves events and state together
    D->>S: deliver(event)
    S->>C: "sourcefed.event", through the daemon
    C-->>S: allow or drop
    S->>A: message in the session
```

The agent's call ends as soon as the monitor is saved. The daemon then starts Sourcefed's own program for the
background work.

## The tools

Each tool is one function, in `monitors.blood`. There is no list of tools to keep and no `match`. A plugin can spread
its tools over as many files as it likes:

```blood
namespace sourcefed

/// Watch something outside and bring its events into this session
@derive(tack.WriteTool)
pub fn monitor_create(name: str, source: str, input: str) -> str needs { tack.Daemon, tack.Session } fails { tack.Refused } {
    let input = std.json.Value.parse(input) ?? fail tack.refuse("invalid_args", "input must be JSON")
    tack.Daemon.start(tack.Work { name: name.clone(), kind: source.clone(), session: tack.Session.here()?, input })?
}

/// List this session's monitors
@derive(tack.ReadTool)
pub fn monitor_list() -> str needs { tack.Daemon, tack.Session } fails { tack.Refused } {
    let names: Vec<str> = []
    for m in tack.Daemon.list(tack.Session.here()?)? { names.push(m.name.clone()) }
    if names.is_empty() { "no monitors" } else { std.text.join(names, "\n") }
}

/// Stop a monitor, keeping its place
@derive(tack.WriteTool)
pub fn monitor_stop(id: str) -> str needs { tack.Daemon } fails { tack.Refused } {
    tack.Daemon.stop(id)?
    "stopped $id"
}
```

- The function's name is the tool's name, its comment is what agents read, and its parameters become the checked
  arguments.
- `ReadTool` or `WriteTool` says whether it changes anything. A function without a comment does not compile.
- `tack build` finds these functions and writes the part that picks one by name. In this test that part was written by
  hand.

## The rest of the plugin

`sourcefed.blood` lists the parts:

```blood
/// Watches outside services and brings what happens there into agent sessions.
namespace sourcefed

pub layer Parts = { daemon.Shared, http.Curl, lua_scripts.Scripts, ForSources }
```

`sources.blood` runs one monitor, and says what its source can call:

```blood
namespace sourcefed

/// Runs one monitor until it is stopped. If it ends early, the daemon runs it again from its saved state.
pub fn work() needs { tack.Job, tack.Files, lua_scripts.Lua } fails { tack.Refused } {
    let work = tack.Job.work()
    let file = tack.Files.read("sources/${work.kind}.lua")?
    lua_scripts.Lua.run(file, "source", tack.value(work))?
}

/// What every source gets on `ctx`, besides `emit`.
layer ForSources: tack.Functions needs { tack.Job, tack.Http } {
    fn names() -> Vec<str> { ["save", "http", "sleep"] }
    fn call(name: str, args: Vec<std.json.Value>) -> std.json.Value fails { tack.Refused } {
        if args.is_empty() { fail tack.refuse("bad_call", "$name needs a value") }
        match name {
            "save" => {
                let events: Vec<std.json.Value> = []
                let given = args[0].get("events") ?? .Null
                if given.is_array() { for i in 0..given.len() { events.push(given.at(i) ?? .Null) } }
                tack.Job.save(events, args[0].get("state") ?? .Null)?
            },
            "sleep" => tack.Job.sleep(args[0].as_f64() ?? 60.0)?,
            _ => { return tack.Http.get(args[0].as_str() ?? "")? }
        }
        .Null
    }
}
```

`deliver.blood` decides what happens to a saved event:

```blood
namespace sourcefed

/// Called for each saved event, and again after a crash until it has an outcome.
pub fn deliver(event: tack.Event) -> tack.Outcome needs { tack.Daemon, tack.Session } fails { tack.Refused } {
    match tack.Daemon.ask("sourcefed.event", event)? {
        .Drop(why) => .Dropped(why),
        .Allow => { tack.Session.send(event.session, event.text)?; .Sent }
    }
}
```

## A source

`sources/github-comments.lua`. It loops and waits as it likes; Tack never calls it on a timer.

```lua
-- New comments on a repository's issues and pull requests.
function source(ctx, state)
  state.since = state.since or "2026-12-26T00:00:00Z"
  while true do
    local url = "https://api.github.com/repos/" .. ctx.input.repo .. "/issues/comments?sort=updated&since=" .. state.since
    for _, c in ipairs(ctx.http(url).json) do
      state.since = c.updated_at
      ctx.emit({ id = "comment:" .. c.id, summary = c.user.login .. ": " .. c.body })
    end
    ctx.sleep(60)
  end
end
```

**`state` is a table that lasts.** Set a field as usual; there is nothing to call. It has to be a table because Lua gives
no way to notice a change to a `local` variable.

**Everything between two sleeps is saved together, or not at all.** `ctx.sleep` saves the new events and the state in one
step, and so does the end of the function. The order of the lines in between does not matter.

Saving at each assignment would lose events. Here `state.since` moves forward just before `ctx.emit`, so a crash between
those two lines would skip that comment for good.

The cost: events go out when the source next sleeps, not at the moment of `emit`.

## What happened when it ran

```text
# first run
daemon: saved monitor comments
watching comments
http: https://api.github.com/repos/wrkhse/tack/issues/comments?sort=updated&since=2026-12-26T00:00:00Z
daemon: saved 2 events with state {"since":"2026-12-26T10:01:00Z"}
agent in session-1 gets: mia: Please rename this
daemon: comment:17 sent
daemon: comment:18 dropped, bot comment

# second run, a new process
http: https://api.github.com/repos/wrkhse/tack/issues/comments?sort=updated&since=2026-12-26T10:01:00Z
daemon: saved 0 events with state {"since":"2026-12-26T10:01:00Z"}
```

A source that changed its state, emitted an event and then failed before sleeping saved neither. Killing the program
in the middle of a save was not tried here.

## Still to design

- **Ids still matter.** GitHub includes the last comment again when asked for changes since its time. The daemon
  recognises it by its id, so a source must give the same thing the same id each time.
- **Misspelled arguments.** A tool refuses a missing or wrong argument, but does not yet refuse one it does not know.
- **What a source accepts.** `input` is plain JSON text here. Today each source has its own checked fields, and agents see
  them. Each Lua file should declare its fields.
- **Which hosts a source may reach.** Parts cannot take settings yet.
- **Many monitors at once.** Proposed: one background program, one thread per monitor, with a shared rate limit per
  source. Not tried.
- **Webhooks**, `monitor_status`, and the OpenCode sidebar and `/sourcefed` view are not covered.
