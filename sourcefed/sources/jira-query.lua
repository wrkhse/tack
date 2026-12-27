-- Jira issues matching a JQL query.
fields = { jql = "text", includeExisting = "yes or no?" }
local function search(jql)
  if not jql:lower():find("%f[%w]order%s+by%f[%W]") then jql = jql .. " ORDER BY key ASC" end
  local found, token = {}, nil
  for _ = 1, COLLECTION_LIMIT / 100 + 1 do
    local reply = http(settings.jira .. "/rest/api/3/search/jql?jql=" .. encode(jql) .. "&fields=summary&maxResults=100"
      .. (token and "&nextPageToken=" .. encode(token) or ""), { headers = { accept = "application/json" } })
    local body = reply.json
    if reply.status < 200 or reply.status > 299 then
      local why = table.concat(body and body.errorMessages or {}, "; ")
      error("Jira search answered " .. reply.status .. (why ~= "" and ": " .. why or ""), 0)
    end
    if not body then error("Jira search gave a body that is not JSON", 0) end
    for _, issue in ipairs(body.issues or {}) do found[#found + 1] = { key = issue.key, title = issue.fields and issue.fields.summary or "" } end
    if #found > COLLECTION_LIMIT then return nil end
    token = body.nextPageToken
    if body.isLast ~= false or not token then return found end
  end
end

function poll(input, cursor, now)
  local quoted = '"' .. input.jql .. '"'
  local function event(kind, key, summary, name)
    local url = settings.jira .. "/browse/" .. key
    return { kind = kind, id = kind .. ":" .. key .. ":" .. now, at = now, summary = summary, body = url, actionable = kind == "item.matched",
      subject = { type = "jira-issue", key = key, url = url, title = name } }
  end
  return collection(cursor, search(input.jql), input.includeExisting,
    function(key) return event("item.unmatched", key, "Jira " .. key .. " no longer matches " .. quoted) end,
    function(item) return event("item.matched", item.key, "Jira " .. item.key .. " matches " .. quoted .. ": " .. item.title, item.title) end,
    function()
      return { kind = "error", id = "error:limit:" .. now, at = now, actionable = true,
        summary = "More than 1,000 Jira issues match " .. quoted .. "; matching pauses until fewer match",
        body = "Narrow the JQL. Nothing is reported unmatched while the limit is passed." }
    end)
end
