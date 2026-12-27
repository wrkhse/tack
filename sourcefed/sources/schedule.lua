-- A cron schedule. One time found promptly has fired; times that came while nobody looked were missed.
fields = { cron = "text", job = "text", timezone = "text?" }
every = 15

function poll(input, cursor, now)
  local result = { cursor = { checkedAt = now }, events = {} }
  if not cursor then return result end
  local found = firings(input.cron, input.timezone or "", math.floor(epoch(cursor.checkedAt)), math.floor(epoch(now)))
  if found.count == 0 then return result end

  local fired = found.count == 1 and epoch(now) - epoch(found.latest) <= 120
  local kind = fired and "schedule.fired" or "schedule.missed"
  local times = found.count == 1 and "1 time" or commas(found.count) .. " times"
  result.events[1] = {
    kind = kind, id = kind .. ":" .. input.job .. ":" .. found.latest, at = found.latest, actionable = true,
    summary = "Schedule " .. input.job .. (fired and " fired for " or " missed " .. times .. "; the latest was ") .. found.latest,
    body = not fired and "Sourcefed was not running, or the Mac was asleep, when these times came. This one event stands for all of them." or nil,
    subject = { type = "schedule", key = input.job, job = input.job, at = found.latest, cron = input.cron, timezone = found.zone,
      missed = not fired and found.count or nil },
  }
  return result
end
