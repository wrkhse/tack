-- Each line sent to the watch is one event, written as ID:TEXT.
function source(ctx, state)
  while true do
    local id, text = ctx.receive():match("^([^:]+):(.+)$")
    if id then ctx.emit({ id = id, summary = text }) end
  end
end
