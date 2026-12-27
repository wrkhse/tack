-- Times as text and as seconds since 1970.
local MONTHS = { jan = 1, feb = 2, mar = 3, apr = 4, may = 5, jun = 6, jul = 7, aug = 8, sep = 9, oct = 10, nov = 11, dec = 12 }
local ZONES = { est = -5, edt = -4, cst = -6, cdt = -5, mst = -7, mdt = -6, pst = -8, pdt = -7 }

local function days(y, m, d)
  if m <= 2 then y, m = y - 1, m + 12 end
  return 365 * y + math.floor(y / 4) - math.floor(y / 100) + math.floor(y / 400) + math.floor((153 * (m - 3) + 2) / 5) + d - 719469
end

local function seconds(y, m, d, hh, mm, ss, zone)
  local sign, zh, zm = (zone or ""):match("^([+-])(%d%d):?(%d%d)$")
  local offset = sign and (zh * 60 + zm) * (sign == "-" and -60 or 60) or (ZONES[(zone or ""):lower()] or 0) * 3600
  return days(tonumber(y), tonumber(m), tonumber(d)) * 86400 + hh * 3600 + mm * 60 + (tonumber(ss) or 0) - offset
end

-- Reads 2026-11-18T12:00:30Z and Wed, 18 Nov 2026 12:00:30 GMT, and kin.
function epoch(text)
  local y, m, d, rest = text:match("^(%d%d%d%d)%-(%d%d)%-(%d%d)(.*)$")
  if y then
    local hh, mm, ss, zone = rest:match("^[T ](%d%d):(%d%d):?([%d%.]*)%s*(.*)$")
    return seconds(y, m, d, hh or 0, mm or 0, ss, zone)
  end
  local day, name, year, hh, mm, ss, zone = text:match("(%d%d?)%s+(%a%a%a)%a*%s+(%d%d%d%d)%s+(%d%d?):(%d%d):?(%d*)%s*(%S*)")
  local month = name and MONTHS[name:lower()]
  if month then return seconds(year, month, day, hh, mm, ss, zone) end
end

-- 2026-11-18T12:00:30.000Z
function iso(s)
  local ms = math.floor(s * 1000 + 0.0001)
  local day = math.floor(ms / 86400000)
  local left = ms - day * 86400000
  local z = day + 719468
  local era = math.floor(z / 146097)
  local doe = z - era * 146097
  local yoe = math.floor((doe - math.floor(doe / 1460) + math.floor(doe / 36524) - math.floor(doe / 146096)) / 365)
  local doy = doe - (365 * yoe + math.floor(yoe / 4) - math.floor(yoe / 100))
  local mp = math.floor((5 * doy + 2) / 153)
  local m = mp < 10 and mp + 3 or mp - 9
  return ("%04d-%02d-%02dT%02d:%02d:%02d.%03dZ"):format(yoe + era * 400 + (m <= 2 and 1 or 0), m, doy - math.floor((153 * mp + 2) / 5) + 1,
    math.floor(left / 3600000), math.floor(left / 60000) % 60, math.floor(left / 1000) % 60, left % 1000)
end
