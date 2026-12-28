# Traces

A design, not built yet. It is for one question: **what went wrong, and where?**

## What you see

`chauffeur logs` lists what happened, newest last. The output below is made up.

```text
14:02:11  a41f  opencode  shell            refused   38 ms  git push --force
14:02:19  b7c0  opencode  shell            ok        12 ms  git status
14:02:30  c93e  sourcefed pr-233 event 17  delivered  1.2 s
14:02:41  d02b  claude    write            no end            the program was stopped
```

`chauffeur logs a41f` opens one of them:

```text
a41f  shell in opencode, session ses_d458…           38 ms
  chauffeur on_before                                38 ms  refused: ask before a forced push
    rule prefer-cf-over-wrangler.lua                 <1 ms  does not apply
    rule push.lua                                    31 ms  refused
      judge "Did the person ask for this push?"      29 ms  0.08
  sourcefed on_before                                 2 ms  nothing to say
```

| Command           | Shows                                        |
| ----------------- | -------------------------------------------- |
| `PLUGIN logs`     | What this plugin took part in                |
| `tack logs`       | The same for all plugins                     |
| `logs ID`         | One trace, with every plugin in it           |
| `logs ID --full`  | Also what went in and came out               |
| `logs --follow`   | New ones as they come                        |
| `logs --problems` | Only what was refused, failed or never ended |

`--json` works with each, for agents and scripts.

## What is recorded

Everything a plugin does goes through a service of Tack's, so Tack records it and **authors write nothing for it**:

- each tool call and hook: its input, result and time
- each rule that ran, and what it said
- each question to a model, and the number it gave
- each file, site and program reached
- each step of an event, from the source to the agent

An author who wants to add a line uses Blood's own `std.Log.info("...")`. In Lua, `print` does it; today that text is lost.

## How pieces find each other

One tool call can start several programs: two plugins before it, the tool, two plugins after it. They share no memory, but the agent
gives each the same call ID. **The trace's ID is made from the agent, the session and that call ID**, so every program arrives at the
same one without asking.

- An event's trace ID is made from its watch and the event's ID, so it holds from the first poll to the delivery.
- A plugin that asks another passes its trace on in `TRACEPARENT`, the standard way.
- What has no call ID, such as a prompt, is a trace of its own. The session is on every line.

## The file

One JSON line for each step, in `~/.tack/traces/2026-12-28.jsonl`, open to its owner only.

- **It replaces `audit.jsonl`,** which records only file access and never gets smaller.
- **One rule stays from it:** a tool cannot read or change a file unless that can be recorded. Any other line that cannot be written is
  skipped, since a full disk must not stop the agent.
- A call or hook writes a line when it starts and one when it ends, so one that was stopped halfway shows. Steps inside write one.
- **A new file each day,** because programs that write at the same time cannot safely rename one. Old days are deleted.
- Inputs and results are kept whole up to 64 KB each, then cut, with a note of the full size.
- Every value in `~/.tack/tokens` is replaced by its name before writing. **Other secrets are not recognised,** such as a password in a
  command or in a file that was read. They stay in this file until its day is deleted.

## Settings

Without `~/.tack/traces.json`, traces stay on this machine for 7 days, or up to 1 GB. With it, they can also go to any number of places:

```json
{
  "days": 7,
  "megabytes": 1000,
  "send": [
    {
      "to": "otlp",
      "url": "https://AXIOM_DOMAIN",
      "token": "axiom",
      "headers": { "x-axiom-dataset": "tack" }
    },
    { "to": "program", "run": ["/usr/local/bin/my-alerts"], "level": "error" }
  ],
  "plugins": { "chauffeur": { "send": [] } }
}
```

- **`otlp`** is the standard that Axiom, Grafana, Honeycomb and most others take. `token` names a file in `~/.tack/tokens`.
- **`program`** gets the lines on its standard input. This is how to add a transport that Tack does not have.
- `level` is `debug`, `info`, `warn` or `error`. A step is `debug`, a call `info`, a refusal `warn` and a failure `error`.
- `plugins` replaces the settings for one plugin.
- **Inputs, results, paths, commands, questions, reasons and an author's own text are never sent,** to either kind. Only names, IDs,
  times, sizes, decisions and scores are. No setting changes that.

## Sending

A hook has to be quick, so **it only writes to the file and never waits for a network.** One separate program reads the file and sends
what is new. Any plugin's program can be that one: the first to find that nobody is sending starts it, and it ends when there is nothing
left for a minute.

- It remembers how far each place has got. When one is down, it tries again later and the others go on.
- What was not sent before its day is deleted is lost. `logs` says when a place is behind, and why.

## Why not Blood's own `log` package

It is good for one program that keeps running. Tack is many short ones:

- Its file sink asks for a single writer, or a lock around it, when several programs share a file.
- Its exporter sends what its own program recorded and holds that program up while it finishes. That would be each hook.

We do use `std.Log`, the standard interface that package is built on, so a plugin's code is ordinary Blood. OTLP also takes JSON, so
sending needs only `curl`, which Tack uses already.

## Building it

Each step is a commit that works by itself, and is reviewed.

1. **The file and `logs`.** Calls, hooks and every service. Replaces `audit.jsonl`.
2. **One trace across programs.** Call IDs from all four agents, events, and plugins that ask each other. Replaces `sourcefed trace`.
3. **Authors' own lines,** from `std.Log` and Lua's `print`.
4. **Sending,** with both transports.

It is done when:

- a call that two plugins look at is one trace in each of the four agents
- twenty programs writing at once lose or mix no line
- a program killed halfway shows as `no end`
- a token never appears in the file, and no private text in what is sent
- a hook takes at most 2 ms longer than without traces, and no longer when a place to send to is down

## To find out first

- Whether Codex gives a tool the same call ID as it gives the hooks around it. If not, those show as separate traces there.
- Whether OpenCode and Pi give our code the call ID in every hook that is about a tool.
