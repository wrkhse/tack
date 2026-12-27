-- Searching files from the shell. A search that filters a pipe, a quiet one or a count drives a script and is fine.
cooldown = 120

local GREPS = set "grep egrep fgrep"
local SEARCHERS = set "grep egrep fgrep rg ag ack"
local QUIET = set "-q --quiet -c --count --files"
local PATTERN = set "-e -f --regexp --file"
local VALUED = set "-e -f -A -B -C -m -g -t -T -M -j --glob --type --max-count --context --after-context --before-context --regexp --file --include --exclude --exclude-dir"

local function a_log(path)
  return path:find("%.log$") or path == "-" or path:find("^/dev/")
end

local function searches(command)
  local argv = shell.unwrap(command.argv)
  local git = argv[1] == "git" and argv[2] == "grep"
  if not git and not SEARCHERS[argv[1]] then return false end
  for at = 2, #argv do
    if QUIET[argv[at]] then return false end
  end
  if git then return true end
  local grep = GREPS[argv[1]]
  local pattern, recursive, paths, logs, at = false, false, 0, 0, 2
  while argv[at] do
    local arg = argv[at]
    if VALUED[arg] or (not grep and (arg == "-r" or arg == "--replace")) then
      pattern = pattern or PATTERN[arg]
      at = at + 1
    elseif arg:sub(1, 2) == "--" then
      recursive = recursive or arg == "--recursive" or arg == "--dereference-recursive"
      pattern = pattern or arg:find("^%-%-regexp=") or arg:find("^%-%-file=")
    elseif arg:sub(1, 1) == "-" and #arg > 1 then
      recursive = recursive or (grep and arg:find("^%-%a*[rR]"))
    elseif not pattern then
      pattern = true
    else
      paths = paths + 1
      if a_log(arg) then logs = logs + 1 end
    end
    at = at + 1
  end
  if paths > 0 then return logs < paths end
  if grep then return recursive end
  return not command.piped
end

function tool_after(ctx, call)
  for _, command in ipairs(shell.of(call)) do
    if searches(command) then
      return "Search file contents with the grep tool. When a shell script must search files, use rg, not grep -r: it is faster and respects .gitignore."
    end
  end
end
