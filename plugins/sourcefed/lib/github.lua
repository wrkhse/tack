-- Requests to GitHub. A rate limit stops the poll and says how long to wait.
GITHUB = "https://api.github.com"

local function limited(reply, now)
  local h = reply.headers
  -- What GitHub says to anyone without a token, for whom waiting does not help.
  if h["x-ratelimit-limit"] == "0" then error("GitHub answers this only with a token; name one for api.github.com in access/sourcefed.json", 0) end
  local reset = tonumber(h["x-ratelimit-reset"])
  if not h["retry-after"] and h["x-ratelimit-remaining"] == "0" and reset and reset > epoch(now) then
    error({ wait = math.ceil(reset - epoch(now)) })
  end
  wait_for(h)
end

local function send(url, options, now)
  options.headers = options.headers or {}
  options.headers["user-agent"] = "sourcefed"
  options.headers["x-github-api-version"] = "2022-11-28"
  local reply = http(url, options)
  if reply.status == 403 or reply.status == 429 then
    local text = reply.text:lower()
    if reply.status == 429 or reply.headers["x-ratelimit-remaining"] == "0" or text:find("rate limit", 1, true) or text:find("abuse detection", 1, true) then
      limited(reply, now)
    end
  end
  return reply
end

function github_get(url, now, etag)
  return send(url, { headers = { accept = "application/vnd.github+json", ["if-none-match"] = etag } }, now)
end

function github_json(reply, url)
  local path = url:sub(#GITHUB + 1)
  if reply.status >= 200 and reply.status < 300 then
    if reply.json == nil then error("GitHub gave a body that is not JSON for " .. path, 0) end
    return reply.json
  end
  error("GitHub " .. reply.status .. " for " .. path .. (reply.text ~= "" and ": " .. cut(reply.text, 200) or ""), 0)
end

function github_query(query, variables, now)
  local reply = send(GITHUB .. "/graphql", { json = { query = query, variables = variables } }, now)
  local body, said = reply.json or {}, {}
  for _, e in ipairs(body.errors or {}) do
    if e.type == "RATE_LIMITED" then limited(reply, now) end
    said[#said + 1] = e.message or "unknown error"
  end
  local why = cut(table.concat(said, "; "), 200)
  if reply.status < 200 or reply.status > 299 then error("GitHub GraphQL " .. reply.status .. (why ~= "" and ": " .. why or ""), 0) end
  if body.data == nil then error("GitHub GraphQL: " .. (why ~= "" and why or "no data"), 0) end
  return body.data
end
