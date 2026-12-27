-- Reads a shell line into its commands: { argv = {...}, piped = bool, redirects = {{ op, target }} }.
-- Nothing is expanded: a variable stays as written. A line it cannot follow still gives what came before.
shell = {}

local KEYWORDS = set "if then else elif fi do done while until { } ! esac"
local HEADERS = set "for case select function"
local NESTING = 8

-- A heredoc's delimiter, read from i: the heredoc, and where the line goes on.
local function heredoc(s, i, strip)
  local raw, after = s:match("^ *([^%s;|&<>()]*)()", i)
  local delimiter, quotes = raw:gsub("['\"\\]", "")
  return { delimiter = delimiter, quoted = quotes > 0, strip = strip }, after
end

-- Where the heredoc's body that starts at i ends, and the body.
local function skip(s, i, doc)
  local body = {}
  while i <= #s do
    local stop = s:find("\n", i, true) or #s + 1
    local line = s:sub(i, stop - 1)
    i = stop + 1
    if doc.strip then line = line:gsub("^\t+", "") end
    if line == doc.delimiter then break end
    body[#body + 1] = line .. "\n"
  end
  return i, table.concat(body)
end

-- Where the $( or backtick at i closes, or one past the end; nil when nothing opens there.
local function closing(s, i)
  if s:sub(i, i) == "`" then return s:find("`", i + 1, true) end
  if s:sub(i, i + 1) ~= "$(" then return nil end
  local open, docs = { ")" }, {}
  i = i + 2
  while true do
    i = s:find("[\\`$\"'()<\n]", i)
    if not i then return #s + 1 end
    local c = s:sub(i, i)
    i = i + 1
    if c == "\\" then
      i = i + 1
    elseif c == open[#open] then
      open[#open] = nil
      if #open == 0 then return i - 1 end
    elseif c == "$" and s:sub(i, i) == "(" then
      open[#open + 1] = ")"
      i = i + 1
    elseif c == "`" then
      i = (s:find("`", i, true) or i - 1) + 1
    elseif open[#open] == ")" then
      if c == "'" then
        i = (s:find("'", i, true) or #s) + 1
      elseif c == '"' then
        open[#open + 1] = '"'
      elseif c == "(" then
        open[#open + 1] = ")"
      elseif c == "<" and s:sub(i, i + 1) == "<<" then
        i = i + 2
      elseif c == "<" and s:sub(i, i) == "<" then
        local strip = s:sub(i + 1, i + 1) == "-"
        docs[#docs + 1], i = heredoc(s, i + (strip and 2 or 1), strip)
      elseif c == "\n" then
        for _, doc in ipairs(docs) do i = skip(s, i, doc) end
        docs = {}
      end
    end
  end
end

-- The text inside the $( or backtick at i.
local function inside(s, i, stop)
  return s:sub(i + (s:sub(i, i) == "$" and 2 or 1), stop - 1)
end

local function add(out, command)
  local argv, first = command.argv, 1
  while KEYWORDS[argv[first]] do first = first + 1 end
  local last = #argv
  if last >= first and argv[last] == "}" then last = last - 1 end
  local words = {}
  for at = first, last do words[#words + 1] = argv[at] end
  if HEADERS[words[1]] or (#words == 0 and #command.redirects == 0) then return end
  command.argv = words
  out[#out + 1] = command
end

function shell.commands(s, depth, out)
  depth, out = depth or 0, out or {}
  local command, target = { argv = {}, redirects = {} }, nil
  local word, piped, docs, nested, ticked = nil, false, {}, {}, false

  local function take(text)
    if target then
      target.target, target = text, nil
    elseif #command.argv > 0 or not text:find("^[%a_][%w_]*=") then
      command.argv[#command.argv + 1] = text
    end
  end
  local function flush()
    if word then take(word) end
    word = nil
  end
  local function operator(op)
    flush()
    target = nil
    local was, pipe = piped, op == "|" or op == "|&"
    piped = pipe
    if #command.argv > 0 or #command.redirects > 0 then
      command.piped = was
      add(out, command)
      command = { argv = {}, redirects = {} }
    elseif not pipe then
      piped = was and op == "("
    end
  end
  local function redirect(op)
    target = { op = op, target = "" }
    command.redirects[#command.redirects + 1] = target
  end

  local i = 1
  while i <= #s do
    local c, two = s:sub(i, i), s:sub(i, i + 1)
    if c == "'" then
      local stop = s:find("'", i + 1, true) or #s + 1
      word = (word or "") .. s:sub(i + 1, stop - 1)
      i = stop + 1
    elseif c == '"' then
      local parts = { word or "" }
      i = i + 1
      while i <= #s and s:sub(i, i) ~= '"' do
        local plain, after = s:match('^([^"\\`$]+)()', i)
        local stop = not plain and closing(s, i)
        if plain then
          i = after
        elseif stop then
          nested[#nested + 1] = inside(s, i, stop)
          plain, i = s:sub(i, stop), stop + 1
        else
          if s:find('^\\["\\$`\n]', i) then i = i + 1 end
          plain, i = s:sub(i, i), i + 1
        end
        parts[#parts + 1] = plain
      end
      word = table.concat(parts)
      i = i + 1
    elseif c == "\\" then
      local next = s:sub(i + 1, i + 1)
      word = (word or "") .. (next == "\n" and "" or next)
      i = i + 2
    elseif c == "#" and not word then
      i = s:find("\n", i, true) or #s + 1
    elseif c == " " or c == "\t" or c == "\r" then
      flush()
      i = i + 1
    elseif c == "\n" then
      operator(c)
      i = i + 1
      for _, doc in ipairs(docs) do
        local body
        i, body = skip(s, i, doc)
        local at = doc.quoted and #body + 1 or 1
        while at <= #body do
          at = body:find("[\\$`]", at)
          if not at then break end
          local stop = closing(body, at)
          if stop then
            nested[#nested + 1] = inside(body, at, stop)
            at = stop + 1
          else
            at = at + (body:sub(at, at) == "\\" and 2 or 1)
          end
        end
      end
      docs = {}
    elseif c == ";" or c == "(" or c == ")" then
      operator(c)
      i = i + (two == ";;" and 2 or 1)
    elseif c == "`" then
      ticked = not ticked
      operator(ticked and "(" or ")")
      i = i + 1
    elseif two == "$(" then
      operator("(")
      i = i + 2
    elseif c == "|" or two == "&&" then
      local op = (two == "||" or two == "|&" or two == "&&") and two or c
      operator(op)
      i = i + #op
    elseif two == "&>" then
      flush()
      local op = s:match("^&>>?", i)
      redirect(op)
      i = i + #op
    elseif c == "&" then
      operator(c)
      i = i + 1
    elseif c == ">" or c == "<" then
      local op = s:match(c == ">" and "^>[>&|]*" or "^<[<&>%-]*", i)
      i = i + #op
      -- A descriptor written just before it (2>) belongs to it.
      if word and word:find("^%d+$") then
        op, word = word .. op, nil
      else
        flush()
      end
      redirect(op)
      if op:find("<<%-?$") and not op:find("<<<$") then
        local doc
        doc, i = heredoc(s, i, op:sub(-1) == "-")
        docs[#docs + 1] = doc
        take(doc.delimiter)
      end
    else
      local plain = s:match("^[^%s'\"\\;()`$|&<>]+", i) or c
      word = (word or "") .. plain
      i = i + #plain
    end
  end
  flush()
  if #command.argv > 0 or #command.redirects > 0 then
    command.piped = piped
    add(out, command)
  end
  -- What a substitution inside double quotes runs counts too.
  for _, text in ipairs(nested) do
    if depth < NESTING then
      shell.commands(text, depth + 1, out)
    else
      out[#out + 1] = { argv = { text }, redirects = {}, piped = false }
    end
  end
  return out
end

-- Programs that run the command after them, with their options that take a value.
local WRAPPERS = {
  sudo = set "-u -g -C -h -p -U -r -t",
  doas = set "-u",
  env = set "-u --unset -C --chdir -S --split-string",
  nice = set "-n --adjustment",
  nohup = {},
  time = set "-f --format -o --output",
  command = {},
  exec = set "-a",
  timeout = set "-s --signal -k --kill-after",
  gtimeout = set "-s --signal -k --kill-after",
  stdbuf = set "-i -o -e",
  xargs = set "-I -n -P -L -d -E -s -a",
}

local function base(word) return (word:match("[^/]*$")) end

-- The words of the command a wrapper runs, its program named without its folder.
function shell.unwrap(argv)
  local at = 1
  while argv[at] and WRAPPERS[base(argv[at])] do
    local name = base(argv[at])
    at = at + 1
    while argv[at] and (argv[at]:sub(1, 1) == "-" or argv[at]:find("=", 1, true)) do
      at = at + (WRAPPERS[name][argv[at]] and 2 or 1)
    end
    if name:find("timeout$") then at = at + 1 end
  end
  local words = {}
  for from = at, #argv do words[#words + 1] = argv[from] end
  if words[1] then words[1] = base(words[1]) end
  return words
end

-- Whether a redirect points at a descriptor, as 2>&1 does, not at a file.
function shell.duplicates(redirect)
  return redirect.op:sub(-1) == "&" and (redirect.target:find("^%d+$") or redirect.target == "-") and true or false
end

-- The commands of a call to the agent's shell; none for another tool.
function shell.of(call)
  if call.tool ~= "shell" or type(call.input.command) ~= "string" then return {} end
  return shell.commands(call.input.command)
end
