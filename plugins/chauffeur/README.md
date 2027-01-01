# Chauffeur

Chauffeur keeps agents to your rules. A rule is a small Lua, JavaScript or Python file, and a save counts at the next call.

```bash
chauffeur install claude      # or opencode, codex, pi
chauffeur rules               # which rules count in this folder
```

## Rules for tool calls

These go in `~/.config/chauffeur/tools`, or in `.chauffeur/tools` of a project you trust. Helpers go in `lib` beside that folder.

```lua
cooldown = 120   -- seconds before one session hears the same words again

function tool_before(ctx, call)   -- the text refuses the call
  if call.input.command == "git push --force" then return "Ask before a force push." end
end

function tool_after(ctx, call)    -- the text is told to the agent
end
```

The same rule in JavaScript (`.js`) or Python (`.py`):

```js
var cooldown = 120;
function tool_before(ctx, call) {
  if (call.input.command === "git push --force")
    return "Ask before a force push.";
}
```

```python
cooldown = 120
def tool_before(ctx, call):
    if call["input"].get("command") == "git push --force":
        return "Ask before a force push."
```

- **Helpers in `lib` go with rules in their own language.** Ours give `set("a b")` in Lua and JavaScript, and `words("a b")` in Python.

- **To change or switch off a rule that comes with Chauffeur,** put a file with the same name in your own folder. An empty one switches it off.
- **A project only adds rules.** It cannot replace yours, ours, or the helpers they use.
- **A rule that fails before a call refuses it.** One that fails after a call is only reported.
- **A broken save keeps the last version that worked.**
- **All rules together get about 20 seconds.** After that the call is refused.
- **A shell command is called `shell` in every agent.** Codex edits files with `apply_patch`, and that is the name a rule sees there.
- **Rules guide an agent; they are not a security boundary.** If Chauffeur is gone, calls go on.

## Rules for events

[Sourcefed](../sourcefed) asks the hook `sourcefed.event` about each event. Chauffeur answers it, and so can your own `sourcefed.event` file in `~/.config/tack/hooks` or a trusted project's `.tack/hooks`. These rules go in `events` instead of `tools`, and drop an event by returning why:

```lua
function event(ctx, e)
  if e.summary:find("%[bot%]") then return "bot" end
  if ctx.judge("Is this only a routine success?", e.summary) > 0.8 then return "routine" end
end
```

- **`chauffeur try-event` shows what the rules would do,** without sending anything.
- **When a rule or the model fails, the event is still delivered,** with a warning.
- **`ctx.judge` asks a model** and returns how likely yes is, from 0 to 1. It is Google's `gemini-decision-2` unless
  `~/.tack/model.json` names another. Its key goes in `~/.tack/tokens/model`.
