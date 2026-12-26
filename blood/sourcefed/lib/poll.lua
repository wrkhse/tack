-- Runs a source that has a `poll` function: it is given its input, the cursor it returned last and the time, and returns
-- { cursor =, events = }, or { wait = seconds } when the site wants to be left alone. `done = true` ends the watch.
every = 60

function source(ctx, state)
  local now = ctx.now()
  local held = (ctx.shared(ctx.kind .. "-held") or 0) - epoch(now)
  if held > 0 then return { wait = held, why = "rate limited" } end
  settings, shared = ctx.settings() or {}, ctx.shared(ctx.kind) or {}
  local got = poll(ctx.input, state.cursor, now)
  if next(shared) then ctx.share(ctx.kind, shared) end
  if type(got) == "table" and got.wait then
    local wait = math.max(1, math.min(got.wait, 3600))
    ctx.share(ctx.kind .. "-held", math.max(ctx.shared(ctx.kind .. "-held") or 0, epoch(now) + wait))
    return { wait = wait, why = "rate limited" }
  end
  if type(got) ~= "table" or type(got.events) ~= "table" then error("poll must return { cursor =, events = } or { wait = }", 0) end
  for _, event in ipairs(got.events) do
    -- The cursor knows what was told before, so a check that fails again counts again.
    event.mark = now .. " " .. event.id
    ctx.emit(event)
  end
  state.cursor = got.cursor
  return { wait = math.max(15, ctx.input.every or every), done = got.done }
end

local function is(value, kind)
  if kind == "list" then return type(value) == "table" and (#value > 0 or next(value) == nil) end
  return type(value) == (kind == "text" and "string" or kind == "yes or no" and "boolean" or kind)
end

-- What a source takes, from its table `fields`: "text", "number", "list" or "yes or no", with a ? when it can be left out.
function describe_fields()
  local said = {}
  for name, kind in pairs(fields or {}) do said[#said + 1] = name .. " (" .. kind:gsub("%?", ", optional") .. ")" end
  table.sort(said)
  return table.concat(said, ", ")
end

-- What is wrong with an input, or nothing.
function check_fields(_, input)
  if not fields then return end
  for name in pairs(input) do
    if not fields[name] and not (name == "every" and poll) then return "it has no field " .. name .. "; it takes " .. describe_fields() end
  end
  for name, kind in pairs(fields) do
    local value = input[name]
    if value == nil and not kind:find("?", 1, true) or value ~= nil and not is(value, (kind:gsub("%?", ""))) then
      return "it needs " .. name .. " (" .. kind:gsub("%?", "") .. "); it takes " .. describe_fields()
    end
  end
  if input.every and (not is(input.every, "number") or input.every < 15) then return "every is a number of seconds, 15 or more" end
end
