// Runs a source that has a `poll` function, as lib/poll.lua does for Lua.
var fields = {},
  settings = {},
  shared = {};

function source(ctx, state) {
  const now = ctx.now();
  settings = ctx.settings() ?? {};
  shared = ctx.shared(ctx.kind) ?? {};
  const got = poll(ctx.input, state.cursor, now);
  ctx.share(ctx.kind, shared);
  for (const event of got.events) {
    event.mark = now + " " + event.id;
    ctx.emit(event);
  }
  state.cursor = got.cursor;
  return { wait: ctx.input.every ?? 60 };
}

// What is wrong with an input, or nothing.
function check_fields(_, input) {
  for (const name in input)
    if (!fields[name] && name !== "every") return "it has no field " + name;
  for (const [name, kind] of Object.entries(fields))
    if (typeof input[name] !== kind)
      return "it needs " + name + " (" + kind + ")";
  if (input.every < 15) return "every is a number of seconds, 15 or more";
}
