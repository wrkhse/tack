-- A commit whose message is not a Conventional Commit. One the shell builds ($MSG) cannot be read and is left alone.
cooldown = 120

local KINDS = set "feat fix docs style refactor perf test build ci chore revert"
local EXEMPT = set "Merge Revert fixup! squash! amend!"
local VALUED = set "-C -c --git-dir --work-tree --namespace --config-env"

local function from_shell(call)
  for _, command in ipairs(shell.of(call)) do
    local argv, at = shell.unwrap(command.argv), 2
    while argv[at] and argv[at]:sub(1, 1) == "-" do at = at + (VALUED[argv[at]] and 2 or 1) end
    if argv[1] == "git" and argv[at] == "commit" then
      for from = at + 1, #argv do
        local arg = argv[from]
        local message = arg:match("^%-%-message=(.*)$") or arg:match("^%-%a-m(.*)$") or (arg == "--message" and "")
        if message then
          if message == "" and arg ~= "--message=" then message = argv[from + 1] end
          return message
        end
      end
    end
  end
end

-- The same from Code Mode, where the command sits in a string.
local function from_code(code)
  for at in code:gmatch("git()") do
    local after = at
    while after do at, after = after, code:match("^%s+%-[cC]%s+%S+()", after) end
    local line = code:match("^%s+commit%f[^%w_]([^\n]*)", at)
    if line then
      for from in line:gmatch("()%s%-") do
        local rest = line:match("^%s%-%a*m([=%s].*)$", from) or line:match("^%s%-%-message([=%s].*)$", from)
        rest = rest and (rest:match("^=(.*)$") or rest:match("^%s+(.*)$"))
        local _, message = (rest or ""):match("^\\?([\"'])(.-)\\?%1")
        if message then return message end
      end
      return nil
    end
  end
end

function tool_after(ctx, call)
  local message = from_shell(call)
  if call.tool == "execute" then message = from_code(call.input.code or call.text) end
  if not message or message:find("[$`]") then return end
  local subject = message:match("^%s*([^\n]-)%s*\n") or message:match("^%s*([^\n]-)%s*$")
  if subject == "" or EXEMPT[subject:match("^(%S+) ")] then return end
  local kind, rest = subject:match("^(%l+)(.*)$")
  if KINDS[kind] and rest:gsub("^%([^()]+%)", ""):gsub("^!", ""):find("^: %S") then return end
  return "Use Conventional Commits for commit messages, e.g. `feat(scope): short description` or `fix: ...` (see https://www.conventionalcommits.org/)."
end
