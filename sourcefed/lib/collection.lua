-- Watching a list: what joined it and what left it since the last poll.
COLLECTION_LIMIT = 1000

-- items is nil when there were too many. gone(key), joined(item) and full() each give an event.
function collection(cursor, items, existing, gone, joined, full)
  cursor = cursor or { primed = false, keys = {} }
  if not items then
    return { cursor = { primed = cursor.primed, keys = cursor.keys, overLimit = true }, events = cursor.overLimit and {} or { full() } }
  end
  local known, current, keys, events = set(cursor.keys), {}, {}, {}
  for _, item in ipairs(items) do
    if not current[item.key] then keys[#keys + 1] = item.key end
    current[item.key] = item
  end
  for _, key in ipairs(cursor.keys) do
    if not current[key] then events[#events + 1] = gone(key) end
  end
  for _, key in ipairs(keys) do
    if not known[key] and (cursor.primed or existing) then events[#events + 1] = joined(current[key]) end
  end
  return { cursor = { primed = true, keys = keys, overLimit = false }, events = events }
end
