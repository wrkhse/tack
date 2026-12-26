-- New messages in a Slack thread, or in a whole DM when there is no threadTs. Read-only.
fields = { channelId = "text", threadTs = "text?" }
local function call(method, body, account)
  local reply = http("https://slack.com/api/" .. method, { body = body, account = account, headers = { ["content-type"] = "application/x-www-form-urlencoded" } })
  local said = reply.json or {}
  if reply.status == 200 and said.ok then return said end
  local why = said.error or "HTTP " .. reply.status
  return nil, why, (reply.status == 429 or why == "ratelimited") and reply.headers or nil
end

-- A thread comes oldest first, so a read cut short is safe to keep; a DM comes newest first and is not.
local function messages(input, after, account)
  local method = input.threadTs and "conversations.replies" or "conversations.history"
  local body = "channel=" .. encode(input.channelId) .. (input.threadTs and "&ts=" .. encode(input.threadTs) or "")
    .. "&inclusive=false" .. (after and "&oldest=" .. encode(after) or "") .. "&limit=1000"
  local found, page = {}, ""
  repeat
    local said, why, limited = call(method, body .. page, account)
    if not said then
      if #found > 0 and input.threadTs and after then break end
      if limited then wait_for(limited) end
      return nil, why, method
    end
    for _, m in ipairs(said.messages or {}) do found[#found + 1] = m end
    local next_page = said.response_metadata and said.response_metadata.next_cursor or ""
    page = "&cursor=" .. encode(next_page)
  until next_page == "" or not input.threadTs and not after or #found >= 10000
  return found
end

-- Everyone's name, asked for once an hour for all monitors. A failed read keeps the names we had.
local function names(now, account)
  local at = epoch(now)
  if at < (shared.names_until or 0) then return shared.names or {} end
  local found, page = {}, ""
  repeat
    local ok, said, _, limited = pcall(call, "users.list", "limit=200" .. page, account)
    if not ok or not said then
      if limited then shared.names_until = at + (tonumber(limited["retry-after"]) or 60) end
      return shared.names or found
    end
    for _, user in ipairs(said.members or {}) do found[user.id] = user.real_name or user.name or user.id end
    local next_page = said.response_metadata and said.response_metadata.next_cursor or ""
    page = "&cursor=" .. encode(next_page)
  until next_page == ""
  shared.names, shared.names_until = found, at + 3600
  return found
end

local function check(input, cursor, now)
  cursor = cursor or { primed = false, messageIds = {} }
  local after, account = cursor.primed and cursor.latestTs or nil, nil
  local found, why, method = messages(input, after)
  if why == "not_in_channel" or why == "channel_not_found" then
    -- The person's own token, when there is one, may see what the bot cannot.
    local ok, theirs, their_why = pcall(messages, input, after, "user")
    if not ok and type(theirs) == "table" then error(theirs) end
    if ok then found, why, account = theirs, their_why, "user" end
  end
  if not found then error("slack " .. method .. " failed: " .. why, 0) end

  local known, events, latest = set(cursor.messageIds), {}, cursor.latestTs
  local who = names(now, account)
  for _, m in ipairs(found) do
    local at = tonumber(m.ts)
    if at and not known[m.ts] then
      known[m.ts] = true
      cursor.messageIds[#cursor.messageIds + 1] = m.ts
      if cursor.primed and at > (tonumber(cursor.latestTs) or 0) then
        events[#events + 1] = { kind = "message", id = "message:" .. m.ts, at = iso(at), actionable = true,
          summary = "Slack " .. (input.threadTs and "thread" or "DM") .. " message by " .. (some(who[m.user] or "") or m.user or "someone"),
          body = some(trim(m.text or "")) or "[message without text]" }
      end
      if at > (tonumber(latest) or 0) then latest = m.ts end
    end
  end
  return { cursor = { primed = true, messageIds = last(cursor.messageIds, 500), latestTs = latest }, events = events }
end

function poll(input, cursor, now) return deferring(check, input, cursor, now) end

function webhook(ctx, request)
  local at = request.headers["x-slack-request-timestamp"] or ""
  local late = math.abs((tonumber(at) or 0) - epoch(ctx.now())) > 300
  if late or not ctx.signed("slack-webhook", "v0:" .. at .. ":" .. request.body, (request.headers["x-slack-signature"] or ""):match("^v0=(%x+)$")) then
    return { refused = "invalid signature" }
  end
  local said = json(request.body) or {}
  if said.type == "url_verification" then return { reply = { challenge = said.challenge } } end
  local event = said.event or {}
  if said.type ~= "event_callback" or event.type ~= "message" then return end
  -- A message outside a thread has a time of its own, so it wakes no watch on another thread.
  return { wake = { channelId = event.channel, threadTs = event.thread_ts or event.ts } }
end
