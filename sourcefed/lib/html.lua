-- Plain text and Markdown out of HTML.
local ENTITIES = { amp = "&", lt = "<", gt = ">", quot = '"', apos = "'", nbsp = " " }

local function character(n)
  if n < 0x80 then return string.char(n) end
  local tail, lead = "", n < 0x800 and 0xC0 or n < 0x10000 and 0xE0 or 0xF0
  for _ = 1, n < 0x800 and 1 or n < 0x10000 and 2 or 3 do
    tail = string.char(0x80 + n % 64) .. tail
    n = math.floor(n / 64)
  end
  return string.char(lead + n) .. tail
end

function decode_entities(s)
  return (s:gsub("&(#?%w+);", function(name)
    local digits = name:match("^#(%d+)$")
    local n = digits and tonumber(digits) or tonumber(name:match("^#[xX](%x+)$") or "", 16)
    if n then return n > 0 and n <= 0x10FFFF and not (n >= 0xD800 and n < 0xE000) and character(n) or nil end
    return ENTITIES[name:lower()]
  end))
end

local TAGS = {
  br = "\n", hr = "\n\n---\n\n", p = "\n\n", div = "\n\n", details = "\n\n", summary = "\n\n", table = "\n\n", ul = "\n", ol = "\n",
  li = "\n* ", ["/li"] = "", tr = "\n| ", ["/tr"] = "", ["/td"] = " | ", ["/th"] = " | ", td = "", th = "",
  b = "**", strong = "**", i = "_", em = "_", code = "`", pre = "\n```\n",
}

-- Bots post blocks of HTML in comments. Text without a tag is left as it is.
function markdown(text)
  if not text or not text:find("</?%a[%w]*[^>]*>") then return text end
  local out = text:gsub("<!%-%-.-%-%->", ""):gsub("<[aA]%s[^>]-href=[\"']([^\"']*)[\"'][^>]*>(.-)</[aA]>", "[%2](%1)")
  out = out:gsub("<[iI][mM][gG][^>]*>", ""):gsub("<[hH](%d)[^>]*>", function(n) return "\n\n" .. ("#"):rep(tonumber(n)) .. " " end)
  out = out:gsub("<(/?)(%a%w*)[^>]*>", function(close, tag)
    tag = tag:lower()
    return TAGS[close .. tag] or TAGS[tag] or (tag:find("^h%d$") and "\n\n") or ""
  end)
  out = trim((decode_entities(out):gsub("[ \t]+\n", "\n"):gsub("\n\n\n+", "\n\n")))
  return out ~= "" and out or text
end
