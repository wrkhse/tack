# Sourcefed on Tack

**Status:** a design sketch, 26 Dec 2026. The code below was compiled and run, but every part of Tack it uses was a
stand-in: a daemon that prints, two canned GitHub comments, and a filter that drops bots.

## Who does what

| Sourcefed                                        | Tack                                                                 |
| ------------------------------------------------ | -------------------------------------------------------------------- |
| The monitor tools agents call                    | Turning them into agent tools, commands and MCP                      |
| What a source is, and which functions it gets    | Running Lua with limits, HTTP with the token added                   |
| The sources: GitHub, Jira, Slack, schedules, Yab | Saving events and each monitor's place, and restarting after a crash |
| How an event is worded and when it is sent       | Asking other plugins, and reaching the agent's session               |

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
    S->>D: ctx.emit, saved before it returns
    D->>S: deliver(event)
    S->>C: "sourcefed.event", through the daemon
    C-->>S: allow or drop
    S->>A: message in the session
```

The agent's call ends as soon as the monitor is saved. The daemon then starts Sourcefed's own program for the
background work.

## The plugin

`sourcefed.blood` says what the plugin is made of and what agents can call:

```blood
/// Watches outside services and brings what happens there into agent sessions.
namespace sourcefed

pub layer Parts = { daemon.Shared, http.Curl, lua_scripts.Scripts, ForSources }

@derive(tack.Tools, std.Json, cli.Command)
@std.Json(rename_all: "snake_case", deny_unknown_fields)
pub enum Tools {
    /// Watch something outside and bring its events into this session
    @tack.Tools(access: .Write)
    MonitorCreate { name: str, source: str, input: str },
    /// List this session's monitors
    @tack.Tools(access: .Read)
    MonitorList {},
    /// Stop a monitor, keeping its place
    @tack.Tools(access: .Write)
    MonitorStop { id: str },
    /// Start a stopped monitor from where it was
    @tack.Tools(access: .Write)
    MonitorStart { id: str },
}

pub fn run(tool: Tools) -> str needs { tack.Daemon, tack.Session } fails { tack.Refused } {
    match tool {
        .MonitorCreate { name, source, input } => {
            let input = std.json.Value.parse(input) ?? fail tack.refuse("invalid_args", "input must be JSON")
            tack.Daemon.start(tack.Work { name: name.clone(), kind: source.clone(), session: tack.Session.here()?, input })?
        }
        .MonitorList {} => {
            let names: Vec<str> = []
            for m in tack.Daemon.list(tack.Session.here()?)? { names.push(m.name.clone()) }
            if names.is_empty() { "no monitors" } else { std.text.join(names, "\n") }
        }
        .MonitorStop { id } => { tack.Daemon.stop(id)?; "stopped $id" }
        .MonitorStart { id } => { tack.Daemon.resume(id)?; "started $id" }
    }
}
```

`sources.blood` runs one monitor, and gives its source four functions:

```blood
namespace sourcefed

/// Runs one monitor until it is stopped. If it ends early, the daemon runs it again from its saved place.
pub fn work() needs { tack.Job, tack.Files, lua_scripts.Lua } fails { tack.Refused } {
    let work = tack.Job.work()
    let file = tack.Files.read("sources/${work.kind}.lua")?
    lua_scripts.Lua.run(file, "source", tack.value(work))?
}

fn text_of(v: std.json.Value, key: str) -> str fails { tack.Refused } {
    let got = v.get(key) ?? .Null
    (got.as_str() ?? fail tack.refuse("bad_event", "an event needs $key")).clone()
}

/// What every source gets on `ctx`.
layer ForSources: tack.Functions needs { tack.Job, tack.Http } {
    fn names() -> Vec<str> { ["emit", "remember", "http", "sleep"] }
    fn call(name: str, args: Vec<std.json.Value>) -> std.json.Value fails { tack.Refused } {
        if args.is_empty() { fail tack.refuse("bad_call", "$name needs a value") }
        match name {
            "emit" => tack.Job.save(text_of(args[0], "id")?, text_of(args[0], "summary")?, args[0])?,
            "remember" => tack.Job.remember(args[0])?,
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
function source(ctx)
  local since = ctx.cursor or "2026-12-26T00:00:00Z"
  while true do
    local url = "https://api.github.com/repos/" .. ctx.input.repo .. "/issues/comments?sort=updated&since=" .. since
    for _, c in ipairs(ctx.http(url).json) do
      ctx.emit({ id = "comment:" .. c.id, summary = c.user.login .. ": " .. c.body })
      since = c.updated_at
    end
    ctx.remember(since)
    ctx.sleep(60)
  end
end
```

- `ctx.emit` returns once the event is saved. From then on a crash cannot lose it.
- `ctx.remember` saves the place to start from next time, as `ctx.cursor`.
- If the program dies between the two, the source emits the same events again. The daemon ignores an id it already has.

## What happened when it ran

```text
daemon: saved monitor comments
watching comments
http: https://api.github.com/repos/wrkhse/tack/issues/comments?sort=updated&since=2026-12-26T00:00:00Z
daemon: saved event comment:17
daemon: saved event comment:18
daemon: saved place "2026-12-26T10:01:00Z"
agent in session-1 gets: mia: Please rename this
daemon: comment:17 sent
daemon: comment:18 dropped, bot comment
```

## Still to design

- **Ids must not change on a repeat.** The issues source ported for the proof puts the time in its ids, so a repeat would
  look like a new event. It needs a different id.
- **What a source accepts.** `input` is plain JSON text here. Today each source has its own checked fields, and agents see
  them. Each Lua file should declare its fields.
- **Which hosts a source may reach.** Parts cannot take settings yet.
- **Many monitors at once.** Proposed: one background program, one thread per monitor, with a shared rate limit per
  source. Not tried.
- **Webhooks**, `monitor_status`, and the OpenCode sidebar and `/sourcefed` view are not covered.
