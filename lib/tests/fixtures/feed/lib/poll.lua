-- Runs a source that has a `poll` function: it is given its input, the cursor it returned last and the time.
fields = {}

function source(ctx, state)
  local now = ctx.now()
  settings, shared = ctx.settings() or {}, ctx.shared(ctx.kind) or {}
  local got = poll(ctx.input, state.cursor, now)
  ctx.share(ctx.kind, shared)
  for _, event in ipairs(got.events) do
    event.mark = now .. " " .. event.id
    ctx.emit(event)
  end
  state.cursor = got.cursor
  return { wait = ctx.input.every or 60 }
end

-- What is wrong with an input, or nothing.
function check_fields(_, input)
  for name in pairs(input) do
    if not fields[name] and name ~= "every" then return "it has no field " .. name end
  end
  for name, kind in pairs(fields) do
    if type(input[name]) ~= kind then return "it needs " .. name .. " (" .. kind .. ")" end
  end
  if input.every and input.every < 15 then return "every is a number of seconds, 15 or more" end
end
