-- One Jira issue: comments, its description, and changes to the fields people follow.
fields = { issueKey = "text" }
local FOLLOWED = set { "summary", "status", "assignee", "priority", "labels" }

local function read(path)
  local reply = http(settings.jira .. "/rest/api/3" .. path, { headers = { accept = "application/json" } })
  if reply.status < 200 or reply.status > 299 then error("Jira " .. reply.status .. " for " .. path, 0) end
  if not reply.json then error("Jira " .. path .. " gave a body that is not JSON", 0) end
  return reply.json, reply.text
end

local function text_of(node)
  if type(node) ~= "table" then return "" end
  if type(node.text) == "string" then return node.text end
  local parts = {}
  for i, child in ipairs(node.content or {}) do parts[i] = text_of(child) end
  return table.concat(parts)
end

local function finished(status)
  local wanted = settings.jira_terminal_status
  return wanted ~= nil and type(status) == "string" and trim(status):lower() == trim(wanted):lower()
end

local function changes(history)
  local parts, done = {}, false
  for _, item in ipairs(history.items or {}) do
    local from = some(item.fromString or item.from or "") or "none"
    local to = some(item.toString or item.to or "") or "none"
    if FOLLOWED[item.field] and from ~= to then
      parts[#parts + 1] = item.field .. ": " .. from .. " → " .. to
      done = done or item.field == "status" and finished(to)
    end
  end
  return some(table.concat(parts, "; ")), done
end

function poll(input, cursor, now)
  local key, events = input.issueKey, {}
  cursor = cursor or { commentIds = {}, changelogIds = {} }
  local comments = read("/issue/" .. key .. "/comment?maxResults=50&orderBy=-created").comments or {}
  local issue, raw = read("/issue/" .. key .. "?expand=changelog&fields=status,description,summary")
  local fields = issue.fields or {}
  local subject = { type = "jira-issue", key = key, url = settings.jira .. "/browse/" .. key, title = title(fields.summary) }
  local function emit(kind, id, at, summary, body, terminal)
    events[#events + 1] = { kind = kind, id = id, at = at or now, summary = "Jira " .. key .. " " .. summary, body = body, actionable = true,
      terminal = terminal, subject = subject }
  end

  local known, first = set(cursor.commentIds), #cursor.commentIds == 0
  for _, comment in ipairs(comments) do
    local id = tonumber(comment.id)
    if not known[id] then
      cursor.commentIds[#cursor.commentIds + 1] = id
      if not first then
        emit("comment", "comment:" .. comment.id, comment.created, "comment by " .. (comment.author and comment.author.displayName or "someone"), text_of(comment.body))
      end
    end
  end

  -- Sourcefed keeps the first 40 characters too, so an edit further in goes unseen in both.
  local version = fields.description and cut(raw:match('"description":%s*(%b{})') or "", 40) or "none"
  if cursor.descriptionVersion and cursor.descriptionVersion ~= version then
    emit("description", "description:" .. version, now, "description updated", text_of(fields.description))
  end
  cursor.descriptionVersion = version

  -- Jira gives the newest change first.
  local histories = issue.changelog and issue.changelog.histories or {}
  known, first = set(cursor.changelogIds), #cursor.changelogIds == 0
  for i = first and 1 or #histories, first and #histories or 1, first and 1 or -1 do
    local history = histories[i]
    local id = tostring(history.id or history.created or "")
    if not known[id] then
      cursor.changelogIds[#cursor.changelogIds + 1] = id
      local what, done = changes(history)
      if not first and what then emit("changelog", "history:" .. id, history.created, what, what, done) end
    end
  end
  return { cursor = cursor, events = events, done = finished(fields.status and fields.status.name) }
end
