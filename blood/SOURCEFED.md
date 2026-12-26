# Sourcefed on Tack

**Status:** a design sketch of the whole plugin, 26 Dec 2026. The code below ran only with stand-ins for Tack: a daemon that
prints, two canned GitHub comments, and a filter that drops bots.

**It is built** in `sourcefed/`, on the real daemon, with sources for GitHub, Jira, Slack, Yab and schedules. Lua sources are
found, swapped and restarted as described here, and `deliver` sends events to OpenCode sessions.
Where the two differ, the built one counts:

- There is no `Parts` list. `tack build` adds the daemon and Lua, and `work` provides its own layers.
- `tack.Files` is called `tack.Scripts`, and calls on `tack.Job` can fail, which is how stopped work ends.
- There is no `tack.Session`. `tack.Plugin.session()` names the session, and `deliver` returns the message instead of sending it.
- `tack.Daemon.ask` returns what every plugin said, not one verdict, and starts their programs without the daemon.
- Old errors are cleared at the next save. `watch` says which file runs.

## Setting it up

Sourcefed reaches nothing until you say so in `~/.tack/access/sourcefed.json`. `token` names a file in `~/.tack/tokens`:

```json
{
  "sites": {
    "api.github.com": { "token": "github" },
    "slack.com": { "token": "slack-bot" },
    "user@slack.com": { "token": "slack-user" },
    "you.atlassian.net": { "token": "jira", "user": "jira-email" }
  },
  "programs": { "yab": ["/Applications/yab.app/Contents/MacOS/yab", "mcp"] },
  "settings": { "jira": "https://you.atlassian.net" }
}
```

`user@slack.com` is optional: your own token, for what the bot may not see. A site that needs a name and a password takes the
name from the file named by `user`.

An edit counts at the next poll. For webhooks, run `sourcefed webhooks`, point a tunnel at `http://127.0.0.1:8788`, and put the
secrets in `~/.tack/tokens/github-webhook` and `slack-webhook`. The paths are `/github` and `/slack`.

## A source that only polls

Most sources need no loop. They have a `poll` function, and say which fields they take:

```lua
fields = { repo = "text", since = "text?" }

function poll(input, cursor, now)
  local reply = http("https://api.example.com/items?repo=" .. encode(input.repo), {})
  return { cursor = reply.json.latest, events = {} }   -- or { wait = seconds }, or done = true to end the watch
end
```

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
    tack.Daemon.start(tack.Work { name: name.clone(), kind: source.clone(), session: tack.Session.here()?, folder: tack.Session.folder()?, input })?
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

fn nearest() -> tack.Script needs { tack.Job, tack.Files } fails { tack.Refused } {
    let work = tack.Job.work()
    if work.kind.contains("/") || work.kind.starts_with(".") { fail tack.refuse("invalid_args", "${work.kind} is not a source's name") }
    tack.Files.nearest("sources/${work.kind}.lua", work.folder)?
}

fn mark(script: tack.Script) -> str { "${script.path}\n${script.text}" }

/// Waits, or returns true early once another working script has taken the place of `running`. A change counts when two
/// looks a second apart agree, so a file caught halfway through a save does not.
fn wait(seconds: f64, running: str) -> bool needs { tack.Job, tack.Files } fails { tack.Refused } {
    let left = seconds
    let last = running.clone()
    while left > 0.0 {
        let nap = if left < 1.0 { left } else { 1.0 }
        tack.Job.sleep(nap)?
        left -= nap
        let script = nearest() ?? continue
        let now = mark(script)
        if now != running && now == last {
            match try lua_scripts.check(script.text) {
                .Ok(_) => { return true },
                .Err(e) => tack.Job.problem("${script.path}: ${e.message}"),
            }
        }
        last = now
    }
    false
}

/// Runs one monitor until it is stopped, each time from its saved state. A failure is tried again after a growing wait,
/// or as soon as the script is edited.
pub fn work() needs { tack.Job, tack.Files, lua_scripts.Lua } fails { tack.Refused } {
    let pause = 5.0f64
    while true {
        let script = nearest()?
        let running = mark(script)
        let given = tack.value(Given { name: tack.Job.work().name, input: tack.Job.work().input, state: tack.Job.work().state, script: running.clone() })
        match try lua_scripts.Lua.run(script.text, "source", given) {
            .Ok(_) => { return },
            .Err(e) => {
                if mark(nearest() ?? script) != running { pause = 5.0; continue }
                tack.Job.problem("${script.path}: ${e.message}")
                if wait(pause, running)? { pause = 5.0 } else if pause < 300.0 { pause *= 2.0 }
            }
        }
    }
}

@derive(std.Json)
struct Given { name: str, input: std.json.Value, state: std.json.Value, script: str }

/// What every source gets on `ctx`, besides `emit`.
layer ForSources: tack.Functions needs { tack.Job, tack.Files, tack.Http } {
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
            "sleep" => {
                let running = if args.len() > 1 { args[1].as_str() ?? "" } else { "" }
                if wait(args[0].as_f64() ?? 60.0, running)? { fail tack.refuse("changed", "the script was edited") }
            },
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

## Where scripts come from, and editing them

A file in the right folder counts; there is nothing to register. The nearest source with the name wins (Steven,
26 Dec 2026):

| Level, nearest first                                             | Folder                         | Needs trust        |
| ---------------------------------------------------------------- | ------------------------------ | ------------------ |
| The monitor's folder, then each parent up to the repository root | `.sourcefed/sources/`          | Yes, once per repo |
| Home                                                             | `~/.config/sourcefed/sources/` | No                 |
| Shipped with the plugin                                          | Inside the program             | No                 |

Each monitor remembers the folder it was made in, because the daemon has none. Rules use the same levels but add up: all
of them run, so a project cannot switch off one of yours.

**An edit takes effect while the source sleeps.** The sleep has already saved the events and the state. It then looks at
the script each second, ends early when another working version is there, and starts that one from the saved state.

One run, with the script changed underneath it:

| Change                              | Result                                                       |
| ----------------------------------- | ------------------------------------------------------------ |
| Home file saved with a syntax error | The old version stays; the error is shown                    |
| Home file fixed                     | The new version starts and `state.n` goes on from 1 to 2     |
| File added at the project's root    | It takes over from home                                      |
| File added in a subfolder           | It takes over from the root                                  |
| That file fails after `emit`        | Neither its event nor its state is saved; the error is shown |
| That file fixed                     | It starts at once, without waiting for the next try          |
| Both project files deleted          | Home takes over again                                        |

In separate runs, an untrusted project and a folder outside the project both used the home file, and with no home file the
shipped one ran.

- **A source that fails is tried again** after 5 seconds, then 10, and so on up to about 5 minutes, or at once when edited.
- **A new version gets the old state,** so scripts need defaults such as `state.since or ...`.

## Still to design

- **Untrusted project files.** They are skipped silently. `sourcefed watching` should say so, and show which file runs.
- **Ids still matter.** GitHub includes the last comment again when asked for changes since its time. The daemon
  recognises it by its id, so a source must give the same thing the same id each time.
- **Many monitors at once.** Each watch is a program of its own. How many a computer can carry was not tried.
- **`monitor_status`**, and the OpenCode sidebar and `/sourcefed` view are not covered.
