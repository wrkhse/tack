# Traces

It is for one question: **what went wrong, and where?** All steps of [Building it](#building-it) are built.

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

An author who wants to add a line uses Blood's own `std.Log.info("...")`, or `print` in Lua. It is a `said` step of the call or hook it is
in, with its level as `about` and its text, with any fields, as `output`, so that it is never sent. In background work it waits with the
poll's other steps, so it is written under the event the poll finds, or not at all.

## How pieces find each other

One tool call can start several programs: two plugins before it, the tool, two plugins after it. They share no memory, but the agent
gives each the same call ID. **The trace's ID is made from the agent, the session and that call ID**, so every program arrives at the
same one without asking.

- An event's trace ID is made from its watch and the event's ID, so it holds from the poll that found it to the delivery.
- **A poll that finds nothing new leaves nothing,** or quiet watches would fill the file. One that fails is a trace of its own, once for as long
  as it goes on failing in the same way without reaching anything outside.
- A plugin that asks another passes its trace on in `TRACEPARENT`, the standard way.
- What has no call ID, such as a prompt, is a trace of its own. The session is on every line that an agent's session is behind.
- What a poll asks another plugin is a trace of its own too, since nobody knows yet whether the poll will find an event.

## The file

One JSON line for each step, in `~/.tack/traces/2026-12-28.jsonl`, open to its owner only.

- **It replaces `audit.jsonl`,** which records only file access and never gets smaller.
- **One rule stays from it:** a tool cannot read or change a file unless that can be recorded. Any other line that cannot be written is
  skipped, since a full disk must not stop the agent.
- A call or hook writes a line when it starts and one when it ends, so one that was stopped halfway shows. Steps inside write one.
- **A new file each day,** because programs that write at the same time cannot safely rename one. Old days are deleted.
- Inputs and results are kept whole up to 64 KB each, then cut, with a note of the full size.
- **Nothing is hidden in the file itself.** It is as private as `~/.tack/tokens`, which is in the same folder. A token is replaced by its
  name when a trace leaves the file: when `logs` shows it, and when it is sent. So no hook has to read a token.
- **Other secrets are not recognised,** such as a password in a command or in a file that was read. They stay until their day is deleted.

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

- **`otlp`** is the standard that Axiom, Grafana, Honeycomb and most others take. `token` names a token kept with `tack token`.
- **`program`** gets the lines on its standard input. This is how to add a transport that Tack does not have.
- `level` is `debug`, `info`, `warn` or `error`. A step is `debug`, a call `info`, a refusal `warn` and a failure `error`. An author's line has its own.
- `plugins` replaces the settings for one plugin.
- **Inputs, results, paths, commands, questions and an author's own text are never sent,** to either kind. No setting changes that. Names,
  IDs, times, sizes, decisions, scores and the reasons for a refusal are. A reason is whatever the plugin wrote, so it can quote a command
  or a path. Known tokens are replaced in it first.

## Sending

A hook has to be quick, so **it only writes to the file and never waits for a network.** One separate program reads the file and sends
what is new. Any plugin's program can be that one: the first to find that nobody is sending starts it, and it ends when there is nothing
left for a minute.

- A new place starts with the oldest day still kept, and goes through each day in order.
- It remembers how far each place has got. When one is down, it tries again later and the others go on.
- What was not sent before its day is deleted is lost. `logs` says when a place is behind, and why.

## What Blood gives us

Blood has an `otel` package, and it does the OpenTelemetry part. We write none of that format ourselves.

| Part                                            | From                                                                                    |
| ----------------------------------------------- | --------------------------------------------------------------------------------------- |
| Trace and span IDs, and `TRACEPARENT`           | Blood's `std.log` and `otel`                                                            |
| What a span is                                  | `otel.SpanData`. It takes any ID and time, so one program can send what others recorded |
| Turning spans into OTLP, and reading the answer | `otel`                                                                                  |
| An author's own lines                           | `std.Log`                                                                               |
| One sender at a time, and when to try again     | `Fs.with_lock` and `pkg/schedule`                                                       |
| Settings, and showing times and columns         | `std.json`, `std.time` and `std.unicode`                                                |
| The shared file, and who sends when             | Tack                                                                                    |
| The request itself                              | `curl`, as for every other site                                                         |

**Why `curl`, when `otel` can send too:** `curl` is given the token on its input, or reads it from its file, so it is never among ours to pass on. Blood's own
sender would need the network in our program, and Blood says that its TLS has not been audited. Once it has, this is one function to replace.
Two things do read tokens themselves: the check of a webhook's signature, as today, and hiding them in `logs` and in what is sent.

**Why the file, when `otel` can queue spans:** its queue is in memory, in one program. A hook's program ends within milliseconds, and would
have to wait for the network first. Blood's `log` package has a file, but it asks for a single writer or a lock around it.

## Building it

Each step is a commit that works by itself, and is reviewed.

1. **The file and `logs`. Built.** Calls and hooks, with each file, site, program and question to a model in them. Replaces `audit.jsonl`.
2. **One trace across programs. Built.** Call IDs from all four agents, events with the background work that finds them, and plugins that
   ask each other. Replaces `sourcefed trace`.
3. **Authors' own lines. Built.** From `std.Log` and Lua's `print`. A function that runs a script needs `std.Log`.
4. **Sending. Built.** Both transports. `otel` only turns spans into OTLP JSON; `curl` posts it. Every program has a hidden
   `send-traces` command that is the sender, and `~/.tack/traces/sent.json` holds how far each place has got and why it is behind. On
   v0.0.28 the `otel` package asks for `.Env` and `.Random`, so each program's packages grant them too.

It is done when:

- a call that two plugins look at is one trace in each of the four agents
- twenty programs writing at once lose or mix no line
- a program killed halfway shows as `no end`
- a token never appears in what `logs` shows or in what is sent, and what is sent holds nothing from a call but the reason for a refusal
- a hook takes at most 2 ms longer than without traces, and no longer when a place to send to is down

## Where each agent gives a call's ID

Seen in Claude Code, OpenCode 2.6.7, Codex 0.180.0 and Pi 1.11.0. The same call has the same ID in both places.

| Agent       | In a hook     | In the tool's own call       |
| ----------- | ------------- | ---------------------------- |
| Claude Code | `tool_use_id` | `_meta.claudecode/toolUseId` |
| OpenCode    | `id`          | `id`                         |
| Codex       | `tool_use_id` | `_meta.callId`               |
| Pi          | `toolCallId`  | `toolCallId`                 |
