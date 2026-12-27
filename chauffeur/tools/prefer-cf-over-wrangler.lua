-- Wrangler where cf does the job. cf has no live logs (tail) and no single secrets yet.
cooldown = 120

local KEPT = set "tail secret help --help -h --version -v"

local function subcommand(argv)
  local words, at = shell.unwrap(argv), 1
  local name, second = words[1], words[2]
  if name == "npx" or name == "bunx" or name == "pnpx" then
    at = 2
    while words[at] and words[at]:sub(1, 1) == "-" do at = at + ((words[at] == "-p" or words[at] == "--package") and 2 or 1) end
  elseif (name == "pnpm" or name == "npm") and (second == "dlx" or second == "exec") then
    at = words[3] == "--" and 4 or 3
  elseif name == "yarn" then
    at = 2
  end
  if words[at] ~= "wrangler" and not (words[at] or ""):find("^wrangler@%S+$") then return nil end
  for from = at + 1, #words do
    if words[from]:sub(1, 1) ~= "-" or KEPT[words[from]] then return words[from] end
  end
end

function tool_after(ctx, call)
  local used = {}
  for _, command in ipairs(shell.of(call)) do used[#used + 1] = subcommand(command.argv) end
  if call.tool == "execute" then
    for sub in (" " .. call.text):gmatch("[%s\"'`;&|(]wrangler%s+([%l-]+)") do used[#used + 1] = sub end
  end
  for _, sub in ipairs(used) do
    if sub ~= "" and not KEPT[sub] then
      return "Prefer the cf CLI or a Cloudflare MCP tool over Wrangler for Cloudflare work; cf covers the public Cloudflare API and Workers projects (see https://developers.cloudflare.com/cf/). Keep Wrangler only for live logs (`wrangler tail`) and single secrets, which cf does not yet support."
    end
  end
end
