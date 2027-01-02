// Runs a source that has a `poll` function, as lib/poll.lua does for Lua: it is given its input, the cursor it returned
// last and the time, and returns { cursor, events }, or { wait: seconds } when the site wants to be left alone.
var every = 60,
  settings = {},
  shared = {};

function source(ctx, state) {
  const now = ctx.now(),
    at = Date.parse(now) / 1000,
    held = ctx.kind + "-held";
  if ((ctx.shared(held) ?? 0) > at)
    return { wait: ctx.shared(held) - at, why: "rate limited" };
  settings = ctx.settings() ?? {};
  shared = ctx.shared(ctx.kind) ?? {};
  const got = poll(ctx.input, state.cursor, now);
  if (Object.keys(shared).length) ctx.share(ctx.kind, shared);
  if (got?.wait) {
    const wait = Math.max(1, Math.min(got.wait, 3600));
    ctx.share(held, Math.max(ctx.shared(held) ?? 0, at + wait));
    return { wait, why: "rate limited" };
  }
  if (!Array.isArray(got?.events))
    throw new Error("poll must return { cursor, events } or { wait }");
  for (const event of got.events) {
    event.mark = now + " " + event.id;
    ctx.emit(event);
  }
  state.cursor = got.cursor;
  return { wait: Math.max(15, ctx.input.every ?? every), done: got.done };
}

function is(value, kind) {
  if (kind === "list") return Array.isArray(value);
  if (kind === "yes or no") return typeof value === "boolean";
  return typeof value === (kind === "text" ? "string" : kind);
}

// What a source takes, from its `fields`: "text", "number", "list" or "yes or no", with a ? when it can be left out.
function describe_fields() {
  const said = Object.entries(globalThis.fields ?? {}).map(
    ([name, kind]) => name + " (" + kind.replace("?", ", optional") + ")",
  );
  return said.sort().join(", ");
}

// What is wrong with an input, or nothing.
function check_fields(_, input) {
  const fields = globalThis.fields;
  if (!fields) return;
  for (const name in input) {
    if (!fields[name] && name !== "every")
      return "it has no field " + name + "; it takes " + describe_fields();
  }
  for (const [name, kind] of Object.entries(fields)) {
    const value = input[name],
      plain = kind.replace("?", "");
    if (value === undefined ? !kind.includes("?") : !is(value, plain))
      return (
        "it needs " + name + " (" + plain + "); it takes " + describe_fields()
      );
  }
  if (
    input.every !== undefined &&
    !(is(input.every, "number") && input.every >= 15)
  )
    return "every is a number of seconds, 15 or more";
}
