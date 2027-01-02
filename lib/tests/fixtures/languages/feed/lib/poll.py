# Runs a source that has a `poll` function, as lib/poll.lua does for Lua.
fields, settings, shared = {}, {}, {}
KINDS = {"number": (int, float)}


def source(ctx, state):
    global settings, shared
    now = ctx.now()
    settings, shared = ctx.settings() or {}, ctx.shared(ctx.kind) or {}
    got = poll(ctx.input, state.get("cursor"), now)
    ctx.share(ctx.kind, shared)
    for event in got["events"]:
        event["mark"] = now + " " + str(event["id"])
        ctx.emit(event)
    state["cursor"] = got["cursor"]
    return {"wait": ctx.input.get("every") or 60}


def check_fields(_, input):
    """What is wrong with an input, or nothing."""
    for name in input:
        if name not in fields and name != "every":
            return "it has no field " + name
    for name, kind in fields.items():
        if not isinstance(input.get(name), KINDS[kind]):
            return "it needs " + name + " (" + kind + ")"
    if input.get("every", 15) < 15:
        return "every is a number of seconds, 15 or more"
    return None
