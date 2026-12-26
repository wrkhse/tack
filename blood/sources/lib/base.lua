-- Small things every source needs.
function trim(s) return (s:match("^%s*(.-)%s*$")) end

-- Nothing when a value is missing or empty.
function some(s) if s ~= "" then return s end end

-- The first n characters, never half of one.
function cut(s, n)
  local count = 0
  for i = 1, #s do
    local b = s:byte(i)
    if b < 128 or b >= 192 then
      count = count + 1
      if count > n then return s:sub(1, i - 1) end
    end
  end
  return s
end

function title(s)
  if type(s) == "string" then return some(cut(trim(s), 300)) end
end

-- One part of a form or a query.
function encode(s)
  s = tostring(s):gsub("[^%w%*%-%._ ]", function(c) return ("%%%02X"):format(c:byte()) end)
  return (s:gsub(" ", "+"))
end

function commas(n)
  local s = tostring(n):reverse():gsub("(%d%d%d)", "%1,"):reverse()
  return (s:gsub("^,", ""))
end

function set(list)
  local found = {}
  for _, v in ipairs(list or {}) do found[v] = true end
  return found
end

function last(list, n)
  local kept = {}
  for i = math.max(1, #list - n + 1), #list do kept[#kept + 1] = list[i] end
  return kept
end

-- What a poll that may stop for a rate limit returns: raise { wait = seconds } to stop it.
function deferring(read, ...)
  local ok, got = pcall(read, ...)
  if ok or type(got) == "table" then return got end
  error(got, 0)
end

function wait_for(headers)
  error({ wait = math.max(1, math.ceil(tonumber(headers["retry-after"]) or 60)) })
end
