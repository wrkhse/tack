-- Open GitHub issues matching labels, a query or numbers.
fields = { repo = "text", labels = "list?", issueNumbers = "list?", assignee = "text?", author = "text?", query = "text?", includeExisting = "yes or no?" }
local LIMIT, MAX_PAGES = COLLECTION_LIMIT, 20

local function describe(input)
  if input.issueNumbers then return "issues #" .. table.concat(input.issueNumbers, ", #") end
  local parts = { (#input.labels == 1 and "label " or "labels ") .. table.concat(input.labels, ", ") }
  if input.assignee then parts[#parts + 1] = "assignee " .. input.assignee end
  if input.author then parts[#parts + 1] = "author " .. input.author end
  if input.query then parts[#parts + 1] = '"' .. input.query .. '"' end
  return table.concat(parts, ", ")
end

local function numbered(input, now)
  local found = {}
  for _, number in ipairs(input.issueNumbers) do
    local url = GITHUB .. "/repos/" .. input.repo .. "/issues/" .. number
    local reply = github_get(url, now)
    if reply.status == 301 or reply.status == 302 then
      local to = reply.headers.location or ""
      if to:sub(1, #GITHUB + 1) ~= GITHUB .. "/" then
        error("GitHub issue " .. input.repo .. "#" .. number .. " redirected off-origin to " .. to, 0)
      end
      reply = github_get(to, now)
    end
    if reply.status ~= 404 and reply.status ~= 410 then
      local item = github_json(reply, url)
      if item.state == "open" and not item.pull_request then found[#found + 1] = item end
    end
  end
  return found
end

local function search_url(input)
  local terms = { "repo:" .. input.repo, "is:issue", "is:open" }
  for _, label in ipairs(input.labels) do terms[#terms + 1] = 'label:"' .. label .. '"' end
  if input.assignee then terms[#terms + 1] = "assignee:" .. input.assignee end
  if input.author then terms[#terms + 1] = "author:" .. input.author end
  terms[#terms + 1] = input.query
  return GITHUB .. "/search/issues?q=" .. encode(table.concat(terms, " ")) .. "&per_page=100&sort=created&order=asc"
end

local function list_url(input)
  local url = GITHUB .. "/repos/" .. input.repo .. "/issues?state=open&labels=" .. encode(table.concat(input.labels, ",")) .. "&per_page=100"
  if input.assignee then url = url .. "&assignee=" .. encode(input.assignee) end
  if input.author then url = url .. "&creator=" .. encode(input.author) end
  return url
end

-- The issues, or nil when over the limit; then the ETag, and whether nothing changed.
local function listed(input, etag, now)
  local found, url = {}, input.query and search_url(input) or list_url(input)
  for page = 1, MAX_PAGES do
    local reply = github_get(url, now, page == 1 and not input.query and etag or nil)
    if page == 1 and reply.status == 304 then return nil, nil, true end
    local items = github_json(reply, url)
    if input.query then
      if items.incomplete_results then error("GitHub search gave incomplete results for " .. input.repo, 0) end
      if items.total_count > LIMIT then return nil end
      items = items.items
    elseif not reply.text:find("^%s*%[") then
      error("GitHub gave an unexpected issues list for " .. input.repo, 0)
    end
    for _, item in ipairs(items) do
      if not item.pull_request then found[#found + 1] = item end
    end
    if #found > LIMIT then return nil end
    url = (reply.headers.link or ""):match('<([^>]+)>;%s*rel="next"')
    if not url then return found, page == 1 and not input.query and reply.headers.etag or nil end
  end
end

local function check(input, cursor, now)
  if not (input.repo or ""):match("^[%w_.-]+/[%w_.-]+$") then error("repo must be owner/name", 0) end
  if (input.labels == nil) == (input.issueNumbers == nil) then error("give either labels or issueNumbers", 0) end
  local found, etag, unchanged
  if input.issueNumbers then found = numbered(input, now) else found, etag, unchanged = listed(input, cursor and cursor.etag, now) end
  if unchanged then return { cursor = cursor, events = {} } end
  for _, item in ipairs(found or {}) do item.key = input.repo .. "#" .. item.number end

  local filter = describe(input)
  local function event(kind, key, url, summary, name)
    local number = tonumber(key:match("#(%d+)$"))
    return { kind = kind, id = kind .. ":" .. key .. ":" .. now, at = now, summary = summary, body = url, actionable = kind == "item.matched",
      subject = { type = "github-issue", key = key, repo = input.repo, number = number, url = url, title = name } }
  end
  local result = collection(cursor, found, input.includeExisting,
    function(key)
      return event("item.unmatched", key, "https://github.com/" .. key:gsub("#", "/issues/"), "GitHub issue " .. key .. " no longer matches " .. filter)
    end,
    function(item)
      return event("item.matched", item.key, item.html_url, "GitHub issue " .. item.key .. " matches " .. filter .. ": " .. item.title, item.title)
    end,
    function()
      return { kind = "error", id = "error:limit:" .. now, at = now, actionable = true,
        summary = "More than 1,000 GitHub issues in " .. input.repo .. " match " .. filter .. "; matching pauses until fewer match",
        body = "Narrow the labels, assignee, author or query. Nothing is reported unmatched while the limit is passed." }
    end)
  result.cursor.etag = etag
  return result
end

function poll(input, cursor, now) return deferring(check, input, cursor, now) end
