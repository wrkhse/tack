-- A site opened through a browser or a raw web request, where its own command line does it directly.
cooldown = 120

local SITES = {
  { host = { "github%.com" }, cli = set "gh git", uses = { "[%s\"'`;&|(]gh%s", "[%s\"'`;&|(]git%s" },
    say = "Use gh for GitHub repository, PR, issue, and action access instead of browsing GitHub. For source files use gh api or gh repo clone as appropriate." },
  { host = { "[%w-]+%.atlassian%.net" }, cli = set "jira", uses = { "[%s\"'`;&|(]jira%s" },
    say = "Use the jira command line for Jira instead of the browser; the jira-cli skill shows how." },
  { host = { "slack%.com" }, cli = set "slackcli", uses = { "%f[%w_]slackcli%f[^%w_]" },
    say = "Use slackcli for Slack instead of the browser; the slack-cli skill shows how." },
  { host = { "x%.com", "twitter%.com" }, cli = set "twitter-cli twitter", uses = { "%f[%w_]twitter%-cli%f[^%w_]" },
    say = "Use twitter-cli for X/Twitter instead of the browser; the twitter-cli skill shows how." },
}
local FETCHERS = set "curl wget xh http https lynx w3m open"
local FETCHING = set "curl wget xh lynx w3m webfetch navigate playwright puppeteer axios urllib safari"
local METHODS = set "get post put patch delete"

local function any(text, patterns)
  for _, pattern in ipairs(patterns) do
    if text:find(pattern) then return true end
  end
  return false
end

local function names(text, site)
  text = " " .. text:lower()
  for _, host in ipairs(site.host) do
    if text:find("[/%s\"'@.(]" .. host .. "%f[^%w_]") then return true end
  end
  return false
end

local function fetches(text)
  text = text:lower()
  for word in text:gmatch("[%w_]+") do
    if FETCHING[word] then return true end
  end
  for method in text:gmatch("%f[%w_]requests%.([%w_]+)") do
    if METHODS[method] then return true end
  end
  return any(text, { "%f[%w_]fetch%(", "%f[%w_]browse", "browser%f[^%w_]", "%f[%w_]open%s+[\"']?https?:" })
end

local function opened(call, site)
  if call.tool == "webfetch" then return names(call.text, site) end
  if call.tool == "execute" then return names(call.text, site) and not any(" " .. call.text, site.uses) and fetches(call.text) end
  for _, command in ipairs(shell.of(call)) do
    local argv = shell.unwrap(command.argv)
    if not site.cli[argv[1]] then
      for _, arg in ipairs(argv) do
        if names(arg, site) then
          if FETCHERS[argv[1]] or fetches(table.concat(argv, " ")) then return true end
          break
        end
      end
    end
  end
  return false
end

function tool_after(ctx, call)
  local said = {}
  for _, site in ipairs(SITES) do
    if opened(call, site) then said[#said + 1] = site.say end
  end
  if #said > 0 then return table.concat(said, "\n") end
end
