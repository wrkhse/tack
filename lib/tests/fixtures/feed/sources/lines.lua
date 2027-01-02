-- Each line sent to the watch is one event, written as ID:TEXT.
function source(ctx)
  while true do
    local id, text = ctx.receive():match("^([^:]+):(.*)$")
    if id then ctx.emit({ id = id, summary = text }) end
  end
end
