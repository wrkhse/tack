# The agent

The goal: **Tack gives a plugin information about the agent it is in, and ways to control it, and the plugin decides what to do with them.**

This is a design; only steps 1 to 3 of it are built. Checked on 2 January 2027 against OpenCode 2.7.0, Pi 1.12.0, Claude Code 2.1.358 and Codex 0.180.0. _Tried_ means seen in the real agent with fake model providers on this machine. _Read_ means only seen in its types, source or docs.

## What an author writes

Failover, as the hook file `agent.error.lua`. When one provider fails, the session goes on with another:

```lua
function answer(ctx, seen)
  for _, model in ipairs(ctx.agent.models()) do
    if model.provider ~= seen.input.provider then
      ctx.agent.switch(model, seen.input)   -- refused when the person chose another model meanwhile
      return { allow = true }               -- try again now
    end
  end
end
```

Warming a prompt cache, as background work that `on_idle` starts. A sketch, not compiled:

```blood
let s = tack.Agent.session(id)?

for _ in 0..times {
    daemon.Job.sleep(270.0)?
    let said = tack.Agent.ask(id, "Reply with ok.", s.mark)?   // refused when the session has moved on

    if said.cache_read < said.cache_write { break }
}
```

## The service

`tack.Agent`, beside `tack.Outside`. Each function can fail with `tack.Refused`; the code is `unsupported` where the agent cannot do it, and `agent_gone` when no open agent has the session.

| Function                  | Gives or does                                                                                                     | Needed by                      |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| `can()`                   | The names of the functions that work here; none without `read`                                                    | All                            |
| `session(id)`             | Parent, folder, title, model, tokens of the last reply, and `mark`, which changes with each new message           | Failover, warming, skills      |
| `models()`                | Provider, ID, context limit, and prices for input, output, cache read and cache write                             | Failover, warming              |
| `messages(id)`            | The messages since the last compaction: kind, text, tool calls without their results, skills                      | Which skills are already there |
| `tools()`, `skills()`     | Name and description; for a skill also its path and text                                                          | Choosing tools, `load_skill`   |
| `switch(id, model, from)` | Changes the session's model, unless it is no longer `from`                                                        | Failover                       |
| `send(id, text, wake)`    | Adds hidden text; `wake` starts a turn                                                                            | Failover's last word, skills   |
| `ask(id, prompt, mark)`   | One small request on the session's own context, which leaves no message. Gives the text and the tokens, cache too | Warming                        |

In a script these are `ctx.agent.…`, without `id`: a hook's script can only reach its own session. They go through `tack.Functions`, so they work in Lua, JavaScript and Python alike, when the plugin passes them on.

**Left out**, since none of Chauffeur's five features needs it: renaming (`on_start` does it), stopping a turn, starting a session, answering permissions (`on_ask`), and reading other sessions' lists. Hiding tools for one session stays a hook's work: it needs `on_context` to see and change the request's tools, which is a change to that hook, not to this service.

**One thing is missing in `on_error`:** it hears the error but not which model failed. `seen.input` gets `provider`, `id` and `attempt`.

## How a call travels

Only our side in the agent, the JavaScript in OpenCode and Pi, can reach the agent. The plugin's program has to ask it.

**While a hook or tool runs: the program's own pipes.** Today the program gets one JSON on its input and prints one. For a plugin that names `agent` in its manifest, the input stays open:

```text
agent → program   {"result": …, "session": …}                        the hook, as today, on one line
program → agent   {"ask": 1, "what": "switch", "args": {…}}
agent → program   {"ask": 1, "value": null}                          or "refused": {code, message}
program → agent   {"allow": true}                                    a line without "ask" is the answer
```

Tried in OpenCode, with a Python program in the place of a plugin's. In five runs, three questions and answers took about 30 ms with starting Python, and once 95 ms. An answer took at most 2 ms, and twice 9 ms. `view --follow` of the screen already keeps such a pipe open.

- The program gets the word `open` at the end of its command, so one that is started without it knows at once that nobody will answer.
- The hook's own time limit covers the questions too.
- `on_tools` and `on_models` hold up all of OpenCode while they run, so nobody is there to answer. There each call is refused as `unsupported`.

**From background work: the way messages already go.** The daemon saves the question, touches `~/.tack/letters`, and the side that has the session open answers with a hidden command, as it does with `sent` today. Not tried. Three rules keep it safe:

- A question is for now. Without an answer within 30 seconds (`ask`: 2 minutes) it is withdrawn and refused as `agent_gone`. It never waits for an agent to be opened.
- It is claimed before it is carried out, so two open windows do not both do it.
- `mark` and `from` are checked in the agent, just before acting. So a plugin does not have to hear that the person came back.

**The daemon keeps the warming timer**, through `daemon.Job.sleep`. A hook cannot: it is stopped after a minute. Our JavaScript could, but the timer would end with the window, and how often to warm would become Tack's business.

## What each agent can do

● works · ◐ partly · — refused as `unsupported`

| Function          | OpenCode                       | Pi                                         | Claude Code                         | Codex                                                    |
| ----------------- | ------------------------------ | ------------------------------------------ | ----------------------------------- | -------------------------------------------------------- |
| `session`         | ● tried                        | ● context size and ID tried, the rest read | ◐ ID, folder, transcript file; read | ◐ the same; read                                         |
| `models`          | ● with prices, tried           | ● with prices, tried                       | —                                   | ◐ `model/list`; read                                     |
| `messages`        | ● tried                        | ● read                                     | ◐ from the transcript; read         | ◐ from the transcript; read                              |
| `tools`, `skills` | ● skills tried, tools read     | ◐ active tools tried, skills read          | —                                   | ◐ `skills/list`; read                                    |
| `switch`          | ● tried, also across providers | ● tried, also across providers             | — only for a program that hosts it  | — see below                                              |
| `send`            | ● Tack does it today           | ● Tack does it today                       | — `tell` in a hook is the only way  | ◐ `codex queue`, as if the person typed it; Tack does it |
| `ask`             | ● tried                        | — no such call found; Pi warms by itself   | —                                   | — see below                                              |

- **Codex** has `thread/settings/update` (model) and `thread/sample` (a request that leaves no message) in its app server. Whether a second program can use them on a session that is open in Codex's own window was not tried, so they count as no.
- **Pi** refreshes its own prompt cache, and its `cache_warming_decision` event lets an extension say yes or no. A hook for that would fit better than `ask`. Read, not tried.

## Changing provider: the trial

**It works in OpenCode, though not the way Tack does it today.** Two fake providers ran on this machine with a key each. The first always failed, the second answered.

| What was done                                                      | Result                                                                                                               |
| ------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| `on_error` as now: change `model` in `experimental.model.resolve`  | **Fails.** The second provider got no request. OpenCode allows only the same provider there                          |
| `session.switchModel` in the `retry` hook, then retry with no wait | **Works** for 503, 429, 401 and 400. The second provider got the same prompt, with its own key, 0.04 to 0.13 s later |
| The same after a tool had run in that turn                         | **Works.** The tool ran once, and the second provider got its result                                                 |
| The next prompt                                                    | Goes to the second provider: the switch stays                                                                        |
| Pi, `setModel` in `message_end`, 503                               | **Works:** Pi's own retry goes to the second provider                                                                |
| Pi, the same, 401                                                  | **Half:** the model changes, but Pi does not retry and the turn ends. The plugin has to `send` with `wake`           |

Both fake providers speak the same protocol. **Not tried:** going between real providers of different kinds, such as Anthropic to OpenAI, with signed reasoning or images in the history; a smaller context limit; a person who switches at the same moment.

Each of those OpenCode runs also made five small requests on the idle session. Each had the session's messages and all 11 tools, and none showed in the next prompt. That the real cache is hit has to be seen with a real provider, which costs money.

## Permission

**The manifest says what a plugin uses, and the program can do no more than that.** A person reads it in one place:

```json
{ "agent": ["read", "switch", "send", "ask"] }
```

- `tack build` gives the program only those, and `install` prints them. Another function is refused, in the program and again in our side in the agent.
- `read` can show a plugin the whole conversation, `switch` can send it to another company, and `ask` spends the person's money. So they are separate words.
- **No question to the person, and no trust step.** Tack removed `tack trust` on 2 January 2027 (`a5caf4ef`); the commit does not say why. What it left is that a project's scripts count at once, and can already approve and rewrite the agent's commands.
- A plugin that passes `ctx.agent` on therefore gives it to a cloned repository's scripts too. `docs/limits.md` has to say so.

## Replay and logs

- **A replay never reaches an agent.** It gets its own `tack.Agent`, as it gets its own `tack.Outside`. There is no pipe to ask through either, since a person starts it in a terminal.
- `session`, `models`, `tools` and `skills` answer from the recording. `switch`, `send` and `ask` do nothing and give the recorded answer. What was not recorded is refused and shown as `not reached`, and so is an answer over 64 KB, of which the trace keeps only the start.
- Each call is a step in the trace, such as `agent switch two/good`. A step for `messages` keeps only how many there were, so a replay cannot answer it.
- As everywhere, texts and results are never sent out. Of a question to the agent only its time, its size and the code of a refusal are.

## Two smaller gaps

- **A failed MCP tool loses its reason.** `mcp_text` in `lib/modules/broker/outside.blood` says only `reported the TOOL failed`, while the reason is in the result's `content`. Read the text first, and add up to 500 characters of it to the refusal.
- **A plugin's screen knows the folder but not the session.** In OpenCode's `live(folder(session))` the session is known and dropped. Pass it to `view --follow`, so that `tack.Plugin.session()` gives it, and tell the same program when it changes, since a new one would lose a save that is under way. It stays empty on OpenCode's home screen.

## Not chosen

| Instead of this                                       | Why not                                                                                                       |
| ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| More fields in `Verdict`, such as `switch` and `warm` | Cannot ask anything first, and each new wish changes Tack. This is how `on_error` got stuck                   |
| Send all information with every hook                  | Every hook pays for lists that few plugins read                                                               |
| A local server in our side, for hooks and work alike  | One way instead of two, but a port and a key to guard in each window, and finding the right window            |
| The agent's own server, such as `opencode serve`      | Needs the person's password, differs for each agent, and Pi has none                                          |
| One program that stays open for each session          | Faster, but it keeps memory in use, and a plugin's faults would last. Worth another look if 30 ms is too much |

## Size

Estimates, in lines of code without tests: about 600 together.

| Piece                                            | Lines |
| ------------------------------------------------ | ----: |
| The service, its types and the program's side    |   130 |
| The open pipe in `javascript.blood`              |    45 |
| OpenCode's answers (90) and Pi's (70)            |   160 |
| `ctx.agent` for scripts                          |    40 |
| The manifest's `agent`, its schema and `install` |    35 |
| Replay and trace steps                           |    50 |
| Questions from background work                   |   110 |
| The two smaller gaps                             |    30 |

`opencode.blood` has 465 lines with blanks and comments and the lint allows 400 without them, so OpenCode's and Pi's answers need files of their own.

## Building it

Each step is useful by itself, and is proved in `lib/tests/agents.py` with the real agents.

1. **`on_error` changes provider in OpenCode**, with `switchModel`, and hears which model failed. Proof: two fake providers, for 503 and 401 and after a tool call; the second gets the prompt with its own key. Then the line in `docs/limits.md` goes.
2. **The two smaller gaps.** Proof: an MCP server that fails with a reason, and a screen that shows its session.
3. **The pipe, the manifest and the reading functions**, with replay and trace steps. Proof: a plugin prints each in OpenCode and Pi; a plugin without `read` is refused; a replay reaches nothing; a plugin without `agent` takes no longer than before.
4. **`switch` and `send`, and `ctx.agent` in scripts.** Proof: the Lua file above, in OpenCode and Pi, and a person's own switch that wins.
5. **Questions from background work, and `ask`.** Proof: warming stops at the next prompt, with the window closed, and with two windows open only one request goes out.

## Decided

On 2 January 2027, by the person:

1. **Build in the order above**, step 1 first and by itself.
2. **A switch lasts until something changes it back**, as the agents do it. The plugin switches back if it wants to.
3. **`install` prints the permissions**, and there is no trust step and no question at each use.
4. **A cloned project's `.tack` scripts may use all of `ctx.agent`**, when the plugin passes it on. `docs/limits.md` must say plainly what that allows once it exists, in step 4.
5. **A paid trial with real providers only after asking again.**
