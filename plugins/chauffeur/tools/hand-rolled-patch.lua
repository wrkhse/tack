-- Changing project files by script: sed -i or perl -i on them, tee or a redirect into them.
cooldown = 120

local RESULT = set "log logs output outputs result results"

-- A log or a result, such as build-output.txt or logs/run.md. CHANGELOG.md and src/output/ are the project's.
local function output(path)
  path = path:lower()
  local ending = path:match("%.(%a+)$")
  if ending == "out" or ending == "diff" or ending == "patch" then return true end
  local top = path:gsub("^%./", ""):match("^([^/]+)/")
  if top ~= "outputs" and RESULT[top] then return true end
  local name = path:match("[^/]*$")
  local stem = (ending == "txt" or ending == "json" or ending == "log") and name:gsub("%.%a+$", "") or name
  return RESULT[name:match("[^%-_.]*$")] or RESULT[stem:match("[^%-_.]*$")] or false
end

local function written(command)
  local argv = shell.unwrap(command.argv)
  local name, files = argv[1], {}
  -- perl's module and include flags (-MList::Util, -Ilib) are not -i.
  local switch = name == "perl" and "^%-[pnaliw0]*i" or "^%-%a*i"
  local function in_place(arg) return arg:find(switch) or arg:find("^%-%-in%-place") end
  local edits, script = false, false
  for _, arg in ipairs(argv) do
    edits = edits or in_place(arg)
    script = script or arg == "-e"
  end
  if edits and (name == "sed" or name == "gsed" or name == "perl") then
    local at = 2
    while argv[at] do
      local arg = argv[at]
      if arg == "-e" or arg == "-f" or (in_place(arg) and argv[at + 1] == "") then
        at = at + 1
      elseif arg:sub(1, 1) == "-" then
        -- An option.
      elseif not script then
        script = true
      else
        files[#files + 1] = arg
      end
      at = at + 1
    end
  end
  if name == "tee" then
    for at = 2, #argv do
      if argv[at]:sub(1, 1) ~= "-" then files[#files + 1] = argv[at] end
    end
  end
  for _, r in ipairs(command.redirects) do
    if r.op:find(">", 1, true) and not shell.duplicates(r) then files[#files + 1] = r.target end
  end
  return files
end

function tool_after(ctx, call)
  for _, command in ipairs(shell.of(call)) do
    for _, file in ipairs(written(command)) do
      if project.owns(call, file) and not output(project.relative(call, file)) then
        return "Change files with the edit, write, or patch tools, not scripts, heredocs, or redirects. They show the change and keep permission checks working."
      end
    end
  end
end
