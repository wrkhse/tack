-- New entries of an Atom, RSS or JSON feed, read through the Yab browser with its sign-ins.
-- Characters that mail and newsletters pad their previews with.
fields = { url = "text", space = "text?", match = "text?", exclude = "text?" }
local INVISIBLE = { "\194\173", "\205\143", "\216\156", "\225\133\159", "\225\133\160", "\225\158\180", "\225\158\181", "\225\160\142",
  "\226\128[\139-\143]", "\226\128[\170-\174]", "\226\129[\160-\164]", "\227\133\164", "\239\187\191" }

local function clean(s)
  if type(s) == "number" then s = tostring(s) end
  if type(s) ~= "string" then return nil end
  s = s:gsub("<!%[CDATA%[(.-)%]%]>", "%1"):gsub("<[^>]*>", " ")
  s = decode_entities(s):gsub("<[^>]*>", " ")
  for _, c in ipairs(INVISIBLE) do s = s:gsub(c, "") end
  return some(trim((s:gsub("%s+", " "))))
end

-- What is inside each <tag>, in order. Tags match in any case.
local function elements(xml, tag)
  local found, low, at = {}, xml:lower(), 1
  tag = tag:lower()
  while true do
    local open, start = low:find("<" .. tag .. "%f[%s>][^>]*>", at)
    if not open then return found end
    local stop, close = low:find("</" .. tag .. ">", start + 1, true)
    if not stop then return found end
    found[#found + 1] = xml:sub(start + 1, stop - 1)
    at = close + 1
  end
end

local function first(xml, ...)
  for _, tag in ipairs({ ... }) do
    local found = elements(xml, tag)[1]
    if found then return found end
  end
end

local function date(...)
  for i = 1, select("#", ...) do
    local text = clean((select(i, ...)))
    local at = text and epoch(text)
    if at then return iso(at) end
  end
end

local function link_of(xml)
  local fallback
  for attributes in xml:gmatch("<[lL][iI][nN][kK]%s([^>]*)>") do
    local href = attributes:match("href%s*=%s*[\"']([^\"']*)[\"']")
    local rel = attributes:match("rel%s*=%s*[\"']([^\"']*)[\"']")
    if href and (not rel or rel == "alternate") then return decode_entities(href) end
    fallback = fallback or href and decode_entities(href)
  end
  return fallback or clean(first(xml, "link"))
end

local function author_of(xml)
  local author = first(xml, "author")
  local name, email = author and clean(first(author, "name")), author and clean(first(author, "email"))
  if name and email then return name .. " <" .. email .. ">" end
  return name or email or clean(author) or clean(first(xml, "dc:creator"))
end

local function finish(e)
  e.title = e.title or ""
  e.id = e.id or e.link or some(e.title ~= "" and e.at and e.title .. "@" .. e.at or e.title)
  return e
end

local function xml_entry(x)
  return finish { title = clean(first(x, "title")), summary = clean(first(x, "summary", "description", "content", "content:encoded")),
    link = link_of(x), author = author_of(x), id = clean(first(x, "id")) or clean(first(x, "guid")),
    at = date(first(x, "updated"), first(x, "modified"), first(x, "issued"), first(x, "published"), first(x, "pubDate"), first(x, "dc:date")) }
end

local function json_entry(x)
  local author = x.author or x.authors and x.authors[1] or x.from
  local id = x.id or x.guid
  return finish { title = clean(x.title or x.subject or x.name),
    summary = clean(x.summary or x.content_text or x.description or x.content_html or x.body or x.text),
    link = x.url or x.link or x.html_url, author = clean(type(author) == "table" and author.name or author), id = id and tostring(id),
    at = date(x.date_published, x.date_modified, x.updated, x.published, x.date, x.created_at) }
end

local function entries(body, kind)
  local text, read, items = trim(body), xml_entry, nil
  if kind:lower():find("json", 1, true) or text:find("^[{%[]") then
    local data = json(text)
    if not data then error("the JSON feed could not be parsed", 0) end
    read, items = json_entry, text:find("^%[") and data or data.items or data.entries
    if not items then error("the JSON has no items or entries list", 0) end
  else
    local low = text:lower()
    if not (low:find("<feed[%s>]") or low:find("<rss[%s>]") or low:find("<rdf:rdf[%s>]")) then
      error("the page is not an Atom, RSS or JSON feed", 0)
    end
    items = elements(text, "entry")
    if #items == 0 then items = elements(text, "item") end
  end
  local found = {}
  for _, item in ipairs(items) do
    local e = read(item)
    if e.id then found[#found + 1] = e end
  end
  return found
end

local function wanted(input, e)
  local text = table.concat({ e.title, e.summary or "", e.author or "" }, "\n")
  return (not input.match or matches(input.match, text)) and not (input.exclude and matches(input.exclude, text))
end

function poll(input, cursor, now)
  -- The address can be a feed's only secret, so no error repeats more than its host.
  local ok, page = pcall(mcp, "yab", "fetch", { url = input.url, html = true, space = input.space })
  if not ok then error("Yab " .. tostring(page), 0) end
  local status, kind = page:match("^(%d+) · (.-) · ")
  if not status then error("Yab's answer was not the expected shape", 0) end
  if tonumber(status) >= 400 then
    error("yab fetch of " .. (input.url:match("^%a+://([^/:]+)") or "the feed") .. " answered " .. status
      .. ((status == "401" or status == "403") and "; sign in to the site in Yab" or ""), 0)
  end
  local _, head = page:find("\n\n", 1, true)

  cursor = cursor or { primed = false, seenIds = {} }
  local seen, fresh, events = set(cursor.seenIds), {}, {}
  for _, e in ipairs(entries(page:sub((head or #page) + 1), kind)) do
    if not seen[e.id] then
      seen[e.id] = true
      cursor.seenIds[#cursor.seenIds + 1] = e.id
      if cursor.primed and wanted(input, e) then
        -- Oldest first; an entry without a date stays where the feed put it.
        local at = #fresh + 1
        while at > 1 and e.at and fresh[at - 1].at and fresh[at - 1].at > e.at do at = at - 1 end
        table.insert(fresh, at, e)
      end
    end
  end
  for i, e in ipairs(fresh) do
    local body = (e.summary or "") .. (e.summary and e.link and "\n\n" or "") .. (e.link or "")
    events[i] = { kind = "entry", id = "entry:" .. e.id, at = e.at or now, body = some(body), actionable = true,
      summary = "Yab feed entry" .. (e.author and " from " .. e.author or "") .. ": " .. (some(e.title) or "(untitled)") }
  end
  return { cursor = { primed = true, seenIds = last(cursor.seenIds, 1000) }, events = events }
end
