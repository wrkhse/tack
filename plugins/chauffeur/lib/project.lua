-- Whether a path is one of the project's own files: not scratch, system, dependency, build or binary files.
project = {}

local OUTSIDE = { "/tmp/", "/private/", "/var/", "/dev/", "/proc/", "/etc/", "/usr/", "/opt/", "/System/", "~" }
local SCRATCH = set "RUN TMPDIR TMP HOME"
local GENERATED = set "node_modules .cache .cargo .git target dist build"
local BINARY = set "log out png jpg jpeg gif webp ico pdf zip gz tgz bin wasm sqlite db"

local function under(path, folders)
  for _, folder in ipairs(folders) do
    if path:sub(1, #folder) == folder then return folder end
  end
end

-- The workspace and the call's own folder, each ending in a slash.
local function roots(call)
  local found = {}
  for _, root in ipairs { call.workspace, call.input.workdir or "" } do
    if root ~= "" then found[#found + 1] = root:gsub("/$", "") .. "/" end
  end
  return found
end

function project.owns(call, path)
  if path == "" or path:sub(1, 1) == "-" or path:find("$(", 1, true) or under(path, OUTSIDE) then return false end
  if SCRATCH[path:match("^%${?([%w_]+)")] or BINARY[path:lower():match("%.(%w+)$")] then return false end
  for folder in path:gmatch("([^/]*)/") do
    if GENERATED[folder] then return false end
  end
  if path:sub(1, 1) == "/" then return under(path, roots(call)) ~= nil end
  local folder = call.input.workdir
  if not folder or folder == "" then folder = call.workspace end
  return not under(folder, { "/tmp/", "/private/", "/var/" })
end

-- The path below the workspace, when it is there.
function project.relative(call, path)
  return path:sub(#(under(path, roots(call)) or "") + 1)
end
