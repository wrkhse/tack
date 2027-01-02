# Runs a source that has a `poll` function, as lib/poll.lua does for Lua: it is given its input, the cursor it returned
# last and the time, and returns {"cursor", "events"}, or {"wait": seconds} when the site wants to be left alone.
every, settings, shared = 60, {}, {}


def epoch(text):
    """Seconds since 1970 of a time such as 2026-11-18T12:00:30Z."""
    y, m, d = int(text[0:4]), int(text[5:7]), int(text[8:10])
    if m <= 2:
        y, m = y - 1, m + 12
    days = 365 * y + y // 4 - y // 100 + y // 400 + (153 * (m - 3) + 2) // 5 + d - 719469
    return days * 86400 + int(text[11:13]) * 3600 + int(text[14:16]) * 60 + float(text[17:19])


def source(ctx, state):
    global settings, shared
    now = ctx.now()
    at, held = epoch(now), ctx.kind + "-held"
    if (ctx.shared(held) or 0) > at:
        return {"wait": ctx.shared(held) - at, "why": "rate limited"}
    settings, shared = ctx.settings() or {}, ctx.shared(ctx.kind) or {}
    got = poll(ctx.input, state.get("cursor"), now)
    if shared:
        ctx.share(ctx.kind, shared)
    if isinstance(got, dict) and got.get("wait"):
        wait = max(1, min(got["wait"], 3600))
        ctx.share(held, max(ctx.shared(held) or 0, at + wait))
        return {"wait": wait, "why": "rate limited"}
    if not isinstance(got, dict) or not isinstance(got.get("events"), list):
        raise ValueError("poll must return {'cursor', 'events'} or {'wait'}")
    for event in got["events"]:
        event["mark"] = now + " " + str(event["id"])
        ctx.emit(event)
    state["cursor"] = got.get("cursor")
    back = {"wait": max(15, ctx.input.get("every") or every)}
    if got.get("done"):
        back["done"] = True
    return back


KINDS = {"text": str, "number": (int, float), "list": list, "yes or no": bool}


def describe_fields():
    """What a source takes, from its `fields`: "text", "number", "list" or "yes or no", with a ? when it can be left out."""
    said = [name + " (" + kind.replace("?", ", optional") + ")" for name, kind in globals().get("fields", {}).items()]
    return ", ".join(sorted(said))


def check_fields(_, input):
    """What is wrong with an input, or nothing."""
    fields = globals().get("fields")
    if not fields:
        return None
    for name in input:
        if name not in fields and name != "every":
            return "it has no field " + name + "; it takes " + describe_fields()
    for name, kind in fields.items():
        value, plain = input.get(name), kind.replace("?", "")
        if (value is None and "?" not in kind) or (value is not None and not isinstance(value, KINDS[plain])):
            return "it needs " + name + " (" + plain + "); it takes " + describe_fields()
    every = input.get("every")
    if every is not None and (not isinstance(every, (int, float)) or every < 15):
        return "every is a number of seconds, 15 or more"
    return None
