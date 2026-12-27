-- Printing a project file from the shell, where the read tool shows it.
cooldown = 120

local PRINTERS = set "cat head tail less more bat nl sed gsed awk gawk"
-- What may take a printer's output and still show it to the agent.
local SHOWS = set "head tail less more cat nl sed awk cut sort uniq tr fold column"

local function to_file(command)
  for _, r in ipairs(command.redirects) do
    if r.op:find("^[1&]?>") and not shell.duplicates(r) and r.target ~= "/dev/stdout" and r.target ~= "/dev/tty" then return true end
  end
  return false
end

local function printed(command)
  local argv = shell.unwrap(command.argv)
  local name, files = argv[1], {}
  if not PRINTERS[name] then return files end
  local sed, awk = name:find("sed$"), name:find("awk$")
  local valued = {}
  if name == "head" or name == "tail" then valued = set "-n -c" elseif sed or awk then valued = set "-e -f -F -v" end
  local script, at = not (sed or awk), 2
  while argv[at] do
    local arg = argv[at]
    if sed and (arg:find("^%-%a*i") or arg:find("^%-%-in%-place")) then return {} end
    if valued[arg] then
      script = script or arg == "-e" or arg == "-f"
      at = at + 1
    elseif arg:sub(1, 1) == "-" and arg ~= "-" then
      -- An option.
    elseif not script then
      script = true
    else
      files[#files + 1] = arg
    end
    at = at + 1
  end
  return files
end

function tool_after(ctx, call)
  local commands = shell.of(call)
  for at, command in ipairs(commands) do
    local next = commands[at + 1]
    local hidden = to_file(command) or (next and next.piped and not SHOWS[shell.unwrap(next.argv)[1]])
    for _, file in ipairs(hidden and {} or printed(command)) do
      if project.owns(call, file) then
        return "Read project files with the read tool, not shell printers or Python/Node file reads, including scripts that print transformed source. Use build tools for compilation and edit or patch tools for changes."
      end
    end
  end
end
