# Sourcefed

Sourcefed watches things outside and brings what happens there to your agent. In OpenCode, Codex and Pi an event arrives in the session that asked
for it, and wakes the agent. In Claude Code and in a terminal, events are kept in a list.

```bash
sourcefed install opencode
sourcefed sources             # what can be watched, and which fields each takes
sourcefed watch --name pr --source github --input '{"repo":"wrkhse/tack","prNumber":7}'
sourcefed watching            # what is watched, and what is wrong with it
sourcefed events              # what happened, and what became of each event
sourcefed logs                # each event; logs ID shows all that happened to one
sourcefed unwatch pr
```

An agent has the same commands as tools, so you can also just ask it to watch something.

## What it may reach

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

- **Leave out what you do not need.** Public issues on GitHub need no `token`; pull requests always do.
- **A source never sees a token.** It belongs to one site and is added on the way there.
- **`user@slack.com` is optional:** your own token, for what the bot may not see.
- **`user` names a file too,** for a site that needs a name and a password.
- **An edit counts at the next poll.**

## On a server

Watches stop while your laptop sleeps. Sourcefed can run on another machine instead, and its events still arrive in your sessions here:

```bash
# on the server; it prints a token, and a line for cron that keeps it running
sourcefed server open --listen 100.64.0.7:8790

# on your laptop; it asks for the token
sourcefed server use http://100.64.0.7:8790
```

- **All of it runs there:** every watch and event, with the server's access file, tokens and Chauffeur rules. `sourcefed server leave`
  brings it back here.
- **One place for all agents.** The move counts for every agent here, also one you connect later.
- **Stop your watches here first.** Until then it refuses to move, or they would go on where you cannot see them.
  Events still waiting here stay here. When you leave a server, its watches go on there, and the command says so.
- **Start an open Codex again after the move.** OpenCode and Pi notice by themselves.
- **`sourcefed server close`** on the server ends its use from other machines.
- **It never falls back to your laptop.** While the server cannot be reached, a command says so, and events wait there.
- **Keep it inside a private network such as Tailscale, or an `ssh` tunnel.** The token is not encrypted on the way, and whoever has it can
  use Sourcefed there.

## Webhooks

They are optional, and only save waiting for the next poll:

1. Run `sourcefed webhooks`.
2. Point a tunnel at `http://127.0.0.1:8788`. The paths are `/github` and `/slack`.
3. Put the secrets in `~/.tack/tokens/github-webhook` and `~/.tack/tokens/slack-webhook`.

**A webhook brings no event itself.** It wakes the watches it is about, and they ask the site as usual. So a forged or repeated delivery
cannot invent an event, and a lost one loses none. A watch that asked less than 15 seconds ago waits until those are over.

## The path of an event

```mermaid
stateDiagram-v2
    direction LR
    [*] --> new: saved
    [*] --> kept: watch made in Claude Code or a terminal
    new --> dropped: a rule said so
    new --> waiting: let through
    new --> new: failed, tried again later
    waiting --> sent: in the session
```

- **[Chauffeur](../chauffeur) or your own `sourcefed.event` hook file can drop an event.** Without either, every event arrives. Events that are only kept are not checked.
- **When the agent is off, the event waits.** It arrives when the project is opened again in OpenCode, or the session in Codex or Pi.
- **Events lose their content after 30 days.**

## Your own source

Save a Lua, JavaScript or Python file in `~/.config/sourcefed/sources`, or in `.sourcefed/sources` of a project you trust. The nearest file with the name
counts, so you can also replace one of ours. Most sources only need `poll`:

```lua
-- Items from Example.
fields = { repo = "text", since = "text?" }

function poll(input, cursor, now)
  local reply = http("https://api.example.com/items?repo=" .. encode(input.repo), {})
  return { cursor = reply.json.latest, events = {} }   -- or { wait = seconds }, or done = true to end the watch
end
```

`sourcefed try-source` runs one once and shows what it finds.

A source that has to wait for something itself has a `source` function instead, and loops as it likes:

```lua
function source(ctx, state)
  while true do
    local id, text = ctx.receive():match("^(%d+):(.+)$")
    state.last = id
    ctx.emit({ id = id, summary = text })
  end
end
```

- **In JavaScript or Python** a source is written the same way, with `poll` returning `{ cursor, events }` or `{ wait }`, and `fields`,
  `settings` and `shared` as globals.
- **`state` is a table that lasts,** an object in JavaScript and a dict in Python. Each time the source waits, its new events and its state are saved together, or neither is.
- **Give the same thing the same id each time.** An event counts once for each id.
- **A save takes effect while the source sleeps,** and it goes on from its saved state. A version that does not compile is not used.
- **A source that fails is tried again** after 5 seconds, then after longer and longer waits up to about 5 minutes, or at once when you edit it.
- **A rate limit holds every watch of that source.** Watches of one source poll in turn.
