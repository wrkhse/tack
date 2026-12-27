-- Helpers for every rule. The files in this folder run in name order, each before the rule itself.

-- The words of a string as a set: set "a b" is { a = true, b = true }.
function set(words)
  local found = {}
  for word in words:gmatch("%S+") do found[word] = true end
  return found
end
