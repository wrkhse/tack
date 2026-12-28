-- One pull request: reviews, comments, failing checks, conflicts, and its end.
fields = { repo = "text", prNumber = "number" }
local QUERY = [[

query PullRequestData($owner: String!, $name: String!, $number: Int!, $reviewsAfter: String, $contextsAfter: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      title
      state
      mergeable
      mergeStateStatus
      reviews(first: 100, after: $reviewsAfter) {
        nodes {
          databaseId
          author { login }
          state
          submittedAt
          body
        }
        pageInfo {
          hasNextPage
          endCursor
        }
      }
      statusCheckRollup {
        contexts(first: 100, after: $contextsAfter) {
          nodes {
            ... on StatusContext {
              context
              state
              targetUrl
            }
            ... on CheckRun {
              name
              conclusion
              detailsUrl
            }
          }
          pageInfo {
            hasNextPage
            endCursor
          }
        }
      }
    }
  }
}]]
local BAD = { "FAIL", "ERROR", "CANCEL" }

local function pull(input, now, reviews_after, checks_after)
  local owner, name = input.repo:match("^([^/]+)/([^/]+)$")
  if not owner then error("GitHub repository " .. input.repo .. " is not owner/name", 0) end
  local data = github_query(QUERY, { owner = owner, name = name, number = input.prNumber, reviewsAfter = reviews_after, contextsAfter = checks_after }, now)
  return data.repository and data.repository.pullRequest or error("GitHub has no pull request " .. input.repo .. "#" .. input.prNumber, 0)
end

-- The pull request with up to 300 reviews and 500 checks.
local function read(input, now)
  local pr = pull(input, now)
  local function all(page, pages, next_page)
    local found = {}
    for n = 1, pages do
      for _, node in ipairs(page and page.nodes or {}) do found[#found + 1] = node end
      if n == pages or not (page and page.pageInfo and page.pageInfo.hasNextPage) then break end
      page = next_page(page.pageInfo.endCursor)
    end
    return found
  end
  local checks = function(p) return p.statusCheckRollup and p.statusCheckRollup.contexts end
  pr.reviews = all(pr.reviews, 3, function(after) return pull(input, now, after).reviews end)
  pr.checks = all(checks(pr), 5, function(after) return checks(pull(input, now, nil, after)) end)
  return pr
end

local function comments(path, now)
  local found = {}
  for page = 1, 10 do
    local url = GITHUB .. "/repos/" .. path .. "/comments?per_page=100&page=" .. page
    local batch = github_json(github_get(url, now), url)
    for _, comment in ipairs(batch) do found[#found + 1] = comment end
    if #batch < 100 then break end
  end
  return found
end

local function name_of(check) return some(check.name or "") or some(check.context or "") or "check" end
local function state_of(check, otherwise) return some(check.conclusion or "") or some(check.state or "") or otherwise end
local function bad(state)
  for _, word in ipairs(BAD) do if (state or ""):upper():find(word, 1, true) then return true end end
  return false
end
local function sorted(list, f)
  local found = {}
  for i, v in ipairs(list) do found[i] = f(v) end
  table.sort(found)
  return table.concat(found, ",")
end

-- The end of a failed job's log. GitHub sends us to its storage for it; without one the event is only shorter.
local function log_of(input, check, now)
  local job = check.conclusion == "FAILURE" and (check.detailsUrl or ""):match("/actions/runs/%d+/job/(%d+)")
  if not job then return nil end
  local ok, reply = pcall(function()
    local got = github_get(GITHUB .. "/repos/" .. input.repo .. "/actions/jobs/" .. job .. "/logs", now)
    if got.status == 302 then return http(got.headers.location, {}) end
    return got
  end)
  if not ok and type(reply) == "table" then error(reply) end
  if not ok or reply.status ~= 200 then return nil end
  local text = reply.text
  if #text > 200000 then text = text:sub(-200000):gsub("^[^\n]*\n", "") end
  local lines = {}
  text = trim(text):gsub("\r", ""):gsub("\27%[[0-?]*[ -/]*[@-~]", ""):gsub("\27%][^\7]*\7", "")
  for line in (text .. "\n"):gmatch("([^\n]*)\n") do
    line = line:gsub("^.-%f[%w]%d%d%d%d%-%d%d%-%d%dT%d%d:%d%d:%d%d[%.%d]*Z%s*", "", 1):gsub("^std[outer]+%s+", ""):gsub("^|%s*", ""):gsub("%s+$", "")
    local blank = line == "" and (#lines == 0 or lines[#lines] == "")
    if not blank and not line:lower():find("is in dev mode. not recommended for production!", 1, true) then lines[#lines + 1] = line end
  end
  if #lines == 0 then return nil end
  return "\n### Failing log: " .. name_of(check) .. "\n```\n" .. table.concat(last(lines, 60), "\n") .. "\n```"
end

local function check(input, cursor, now)
  local ref, events = "#" .. input.prNumber, {}
  local primed = cursor ~= nil
  cursor = cursor or { reviewIds = {}, commentIds = {}, ciState = "", ciFailureState = "", mergeable = "", prState = "" }
  cursor.historyPrimed, cursor.lineCommentsPrimed, cursor.conversationCommentsPrimed = true, true, true
  local pr = read(input, now)
  local subject = { type = "github-pull-request", key = input.repo .. ref, repo = input.repo, number = input.prNumber, title = title(pr.title) }
  local function emit(kind, id, at, summary, body, actionable, terminal)
    events[#events + 1] = { kind = kind, id = id, at = at or now, summary = summary, body = markdown(body), actionable = actionable,
      terminal = terminal, subject = subject }
  end

  local known = set(cursor.reviewIds)
  for _, review in ipairs(pr.reviews) do
    local login = review.author and review.author.login or "someone"
    local id = "rev:" .. (review.databaseId or login .. "-" .. tostring(review.submittedAt))
    if not known[id] then
      cursor.reviewIds[#cursor.reviewIds + 1] = id
      if primed and review.state ~= "PENDING" and some(trim(review.body or "")) then
        emit("review", id, review.submittedAt, "Review by " .. login .. " [" .. review.state .. "] on " .. ref, review.body,
          review.state == "CHANGES_REQUESTED" or review.state == "COMMENTED")
      end
    end
  end

  known = set(cursor.commentIds)
  local function said(path, prefix, where, before)
    for _, comment in ipairs(comments(path, now)) do
      local id = prefix .. comment.id
      if not known[id] then
        cursor.commentIds[#cursor.commentIds + 1] = id
        local text = before(comment) .. (comment.body or "")
        if primed then
          emit("comment", id, comment.created_at, "Comment by " .. (comment.user and comment.user.login or "someone") .. " on " .. where(comment), text, trim(text) ~= "")
        end
      end
    end
  end
  said(input.repo .. "/pulls/" .. input.prNumber, "c:", function(c) return c.path or ref end,
    function(c) return (c.path or "") .. (c.line and ":" .. c.line or "") .. " — " end)
  said(input.repo .. "/issues/" .. input.prNumber, "issue:", function() return ref end, function() return "" end)

  -- Compared with the failures told last, by name: another check may fail as this one passes.
  local function failures(list) return sorted(list, function(c) return name_of(c) .. ":" .. state_of(c, "FAILURE") end) end
  local failed = {}
  for _, c in ipairs(pr.checks) do if bad(c.conclusion) then failed[#failed + 1] = c end end
  if #failed > 0 and failures(failed) ~= cursor.ciFailureState then
    -- Asked twice: a check that is being run again is not a failure.
    local kept, still = {}, {}
    for _, c in ipairs(read(input, now).checks) do still[name_of(c)] = bad(state_of(c, "PENDING")) end
    for _, c in ipairs(failed) do if still[name_of(c)] then kept[#kept + 1] = c end end
    failed = kept
  end
  local which = failures(failed)
  if #failed > 0 and which ~= cursor.ciFailureState then
    local names, lines, logs = {}, {}, 0
    for i, c in ipairs(failed) do names[i], lines[i] = name_of(c), "- " .. name_of(c) .. ": " .. state_of(c, "FAILURE") end
    for _, c in ipairs(failed) do
      local log = logs < 3 and log_of(input, c, now)
      if log then lines[#lines + 1], logs = log, logs + 1 end
    end
    emit("ci", "ci:" .. which, now, "CI failed on " .. ref .. ": " .. table.concat(names, ", "), nil, true)
    events[#events].body = table.concat(lines, "\n")
  end
  cursor.ciState, cursor.ciFailureState = sorted(pr.checks, function(c) return state_of(c, "PENDING") end), which

  local mergeable = pr.mergeable or pr.mergeStateStatus or "UNKNOWN"
  if mergeable ~= cursor.mergeable and (mergeable == "CONFLICTING" or mergeable == "DIRTY") then
    emit("conflict", "conflict:" .. mergeable, now, "PR " .. ref .. " now has merge conflicts with its base (" .. mergeable .. ")", nil, true)
  end
  cursor.mergeable = mergeable

  local state = pr.state or "OPEN"
  local over = state == "MERGED" or state == "CLOSED"
  if over and state ~= cursor.prState then
    emit("merged", "state:" .. state, now, "PR " .. ref .. (state == "MERGED" and " was MERGED" or " was CLOSED without merging"), nil, state == "MERGED", true)
  end
  cursor.prState = state
  return { cursor = cursor, events = events, done = over }
end

function poll(input, cursor, now) return deferring(check, input, cursor, now) end

-- A delivery about a pull request or an issue wakes the watches on it; any other, such as a finished check, all on its repository.
function webhook(ctx, request)
  if not ctx.signed("github-webhook", request.body, (request.headers["x-hub-signature-256"] or ""):match("^sha256=(%x+)$")) then
    return { refused = "invalid signature" }
  end
  local said = json(request.body) or {}
  if not said.repository then return end
  local pr = said.pull_request or said.issue
  return { wake = { repo = said.repository.full_name, prNumber = pr and pr.number } }
end
