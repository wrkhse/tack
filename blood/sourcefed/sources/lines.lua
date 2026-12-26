-- Each line sent to the watch is one event, written as ID:TEXT.
fields = {}
function source(ctx, state)
  while true do
    local line = ctx.receive()
    local at = line:find(":", 1, true)
    if at and at > 1 then ctx.emit({ id = line:sub(1, at - 1), summary = line:sub(at + 1) }) end
  end
end
