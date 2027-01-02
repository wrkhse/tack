"""Rules and sources in JavaScript and Python do what the same ones in Lua do, within the same limits, in copies of
the fixtures `gate` and `feed` whose folders name those languages.

    python3 lib/tests/languages.py <folder from build.sh>

The engines are made into TACK_ENGINES, or the folder's engines when it is not set.
"""
import json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path
from subprocess import run

HERE = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]).resolve()
ENGINES = os.environ.get("TACK_ENGINES") or str(OUT / "engines")


def build(folder, home):
    return run([OUT / "tack", "build", folder], env=dict(os.environ, TACK_HOME=str(home), TACK_ENGINES=ENGINES), capture_output=True, text=True, timeout=3600)


def plugin(tmp, name):
    """A copy of a fixture whose folders have JavaScript and Python too, with helpers in both."""
    folder = Path(tmp) / "plugins" / name
    shutil.copytree(HERE / "lib/tests/fixtures" / name, folder, ignore=shutil.ignore_patterns("build"))
    shutil.copytree(HERE / "lib/tests/fixtures/languages" / name, folder, dirs_exist_ok=True)
    manifest = folder / "manifest.json"
    manifest.write_text(manifest.read_text().replace('["lua"]', '["lua", "js", "py"]'))
    got = build(folder, Path(tmp) / "home")
    assert got.returncode == 0, got
    return folder / "build" / name

# One triage rule in each language: it refuses to wipe / or ~, and tells about force pushes, long commands and JSON.
RULES = {
    "lua": '''local RISKY = set "rm dd mkfs shred"
function tool_before(ctx, call)
  local command = call.input.command or ""
  if RISKY[command:match("^%S+")] and matches("(^| )[/~]( |$)", command) then return "not on / or ~" end
end
function tool_after(ctx, call)
  local command, words = call.input.command or "", 0
  for _ in command:gmatch("%S+") do words = words + 1 end
  if call.tool ~= "shell" then return end
  if matches("^git push .*--force", command) then return "force push of " .. #command end
  if words > 8 then return words .. " words" end
  local list = json(command)
  if type(list) == "table" then return "a list of " .. #list end
end
''',
    "js": r'''const RISKY = set("rm dd mkfs shred");
function tool_before(ctx, call) {
  const command = call.input.command ?? "";
  if (RISKY[command.split(" ")[0]] && matches("(^| )[/~]( |$)", command)) return "not on / or ~";
}
function tool_after(ctx, call) {
  const command = call.input.command ?? "", words = command.split(/\s+/).filter(Boolean).length;
  if (call.tool !== "shell") return;
  if (matches("^git push .*--force", command)) return "force push of " + command.length;
  if (words > 8) return words + " words";
  const list = json(command);
  if (Array.isArray(list)) return "a list of " + list.length;
}
''',
    "py": '''RISKY = words("rm dd mkfs shred")
def tool_before(ctx, call):
    command = call["input"].get("command", "")
    if command.split(" ")[0] in RISKY and matches("(^| )[/~]( |$)", command):
        return "not on / or ~"
def tool_after(ctx, call):
    command = call["input"].get("command", "")
    if call["tool"] != "shell":
        return None
    if matches("^git push .*--force", command):
        return "force push of " + str(len(command))
    if len(command.split()) > 8:
        return str(len(command.split())) + " words"
    found = json(command)
    if isinstance(found, list):
        return "a list of " + str(len(found))
''',
}
CALLS = [
    ("Before", "shell", "rm -rf /", ("not on / or ~", "", "")), ("Before", "shell", "shred ~", ("not on / or ~", "", "")),
    ("Before", "shell", "rm -rf build", ("", "", "")), ("Before", "shell", "ls /", ("", "", "")),
    ("After", "shell", "git push origin main --force", ("", "force push of 28", "")), ("After", "shell", "git push", ("", "", "")),
    ("After", "shell", "echo a b c d e f g h", ("", "9 words", "")), ("After", "shell", "[1, 2, 3]", ("", "a list of 3", "")),
    ("After", "shell", "echo [1", ("", "", "")), ("After", "read", "git push --force", ("", "", "")),
]
# What each does that it must not, and what is said then, if anything in particular.
HOSTILE = {
    "js": {
        "loop": ("while (true) {}", "steps"), "long": ("let s = 'x'; while (true) s += s;", "string too long"),
        "memory": ("const a = []; for (;;) a.push(new Uint8Array(1e7));", "out of memory"),
        "regex": ("return /^(a+)+$/.test('a'.repeat(40) + 'b');", "steps"), "pattern": ("matches('(a*)*b', 'a'.repeat(30000));", "too slow"),
        "deep": ("const f = () => 1 + f(); return f();", "Maximum call stack size exceeded"), "error": ("throw new Error('no');", "no"), "type": ("return [1];", "something other than text"),
        "host": ("return [require, process, std, os, fetch, XMLHttpRequest].length;", "is not defined"),
    },
    "py": {
        "loop": ("while True:\n        pass", "steps"), "long": ("s = 'x'\n    while True:\n        s += s", "MemoryError"),
        "memory": ("a = []\n    while True:\n        a.append(bytearray(10000000))", "MemoryError"),
        "regex": ("import re\n    return re.match('^(a+)+$', 'a' * 40 + 'b')", "steps"), "pattern": ("matches('(a*)*b', 'a' * 30000)", "too slow"),
        "deep": ("def f():\n        return 1 + f()\n    return f()", "Call stack exhausted"), "error": ("raise ValueError('no')", "no"), "type": ("return [1]", "something other than text"),
        "file": ("return open('/etc/passwd').read()", "EPERM"), "os": ("import os\n    return os.listdir('/')", "no module named 'os'"),
        "sys": ("import sys\n    return sys.path", "no module named 'sys'"),
    },
}


class Home:
    def __init__(self, tmp, program):
        self.dir = Path(tmp).resolve()
        self.bin = str(program)
        self.config = self.dir / "config" / program.name
        self.env = {"HOME": str(self.dir), "XDG_CONFIG_HOME": str(self.dir / "config"), "TACK_HOME": str(self.dir / "tack"), "PATH": os.environ["PATH"]}

    def run(self, *args, **more): return run([self.bin, *args], env=self.env, cwd=self.dir, capture_output=True, text=True, timeout=60, **more)

    def ask(self, when, tool, command, session):
        seen = {"tool": tool, "folder": "/work/app", "session": session, "input": {"command": command}}
        got = self.run("hook", "opencode", when.lower(), input=json.dumps(seen))
        assert got.returncode == 0, got
        said = json.loads(got.stdout)
        return said["refuse"], said["tell"], said["problem"]


def rules(d):
    """The same rule gives the same verdicts in each language, and a rule that misbehaves is stopped within the limits."""
    tools = d.config / "tools"
    tools.mkdir(parents=True)
    for language, text in RULES.items():
        (tools / f"triage.{language}").write_text(text)
        got = [d.ask(when, tool, command, f"{language}{n}") for n, (when, tool, command, _) in enumerate(CALLS)]
        assert got == [want for *_, want in CALLS], (language, got)
        (tools / f"triage.{language}").unlink()
    print(f"ok one triage rule in Lua, JavaScript and Python gives the same {len(CALLS)} verdicts")

    for language, text in CHANCE.items():
        (tools / f"chance.{language}").write_text(text)
        said = {d.ask("After", "shell", "ls", f"{language}chance{n}")[1] for n in range(2)}
        assert len(said) == 1 and "" not in said and (language == "lua" or said.pop().startswith("0 ")), (language, said)
        (tools / f"chance.{language}").unlink()
    print("ok in Lua and JavaScript the same random numbers come each time, and in JavaScript the time is always 0")

    slowest, n = 0, 0
    for language, cases in HOSTILE.items():
        for name, (body, why) in cases.items():
            for when, hook in ("Before", "tool_before"), ("After", "tool_after"):
                text = f"function {hook}(ctx, call) {{ {body} }}" if language == "js" else f"def {hook}(ctx, call):\n    {body}\n"
                (tools / f"mine.{language}").write_text(text)
                begun = time.perf_counter()
                refuse, tell, problem = d.ask(when, "shell", "ls", f"{language}{name}{when}")
                said = refuse if when == "Before" else problem
                assert not tell and f"mine.{language}: " in said and why in said and bool(refuse) != bool(problem), (language, name, when, refuse, tell, problem)
                slowest = max(slowest, time.perf_counter() - begun)
                n += 1
            (tools / f"mine.{language}").unlink()
    assert slowest < 5, slowest
    print(f"ok {n} hostile rules in JavaScript and Python are each stopped with their reason (slowest {slowest:.1f} s)")

    for language, text in COUNT.items():
        for loops, said in (3_000_000, "4499998500000"), (10_000_000, ""):
            (tools / f"count.{language}").write_text(text % loops)
            refuse, tell, problem = d.ask("After", "shell", "ls", f"{language}count{loops}")
            assert tell == said and bool(problem) != bool(said), (language, loops, tell, problem)
        (tools / f"count.{language}").unlink()
    print("ok a loop of 3 million runs in each language, and one of 10 million is stopped in each")


CHANCE = {
    "lua": "function tool_after(ctx, call) return tostring(math.random()) .. ' ' .. tostring(math.random(1, 1000000)) end",
    "js": "function tool_after(ctx, call) { return [Date.now(), performance.now(), new Date().getFullYear(), Math.random()].join(' '); }",
}


# About as much work may be done in each.
COUNT = {
    "lua": "function tool_after(ctx, call) local n = 0 for i = 0, %d - 1 do n = n + i end return tostring(n) end",
    "js": "function tool_after(ctx, call) { let n = 0; for (let i = 0; i < %d; i++) n += i; return String(n); }",
    "py": "def tool_after(ctx, call):\n    n = 0\n    for i in range(%d):\n        n += i\n    return str(n)\n",
}


TICKS = {
    "lua": '''fields = { n = "number" }
function poll(input, cursor, now)
  local events = {}
  for i = (cursor and cursor.seen or 0) + 1, input.n do
    events[#events + 1] = { kind = "tick", id = "tick:" .. i, summary = "tick " .. i .. " of " .. input.n .. (settings.site or "") }
  end
  shared.polls = (shared.polls or 0) + 1
  return { cursor = { seen = input.n, polls = shared.polls }, events = events }
end
''',
    "js": '''var fields = { n: "number" };
function poll(input, cursor, now) {
  const events = [];
  for (let i = (cursor?.seen ?? 0) + 1; i <= input.n; i++) events.push({ kind: "tick", id: "tick:" + i, summary: "tick " + i + " of " + input.n + (settings.site ?? "") });
  shared.polls = (shared.polls ?? 0) + 1;
  return { cursor: { seen: input.n, polls: shared.polls }, events };
}
''',
    "py": '''fields = {"n": "number"}
def poll(input, cursor, now):
    events = []
    for i in range((cursor or {}).get("seen", 0) + 1, input["n"] + 1):
        events.append({"kind": "tick", "id": "tick:" + str(i), "summary": "tick %d of %d%s" % (i, input["n"], settings.get("site", ""))})
    shared["polls"] = shared.get("polls", 0) + 1
    return {"cursor": {"seen": input["n"], "polls": shared["polls"]}, "events": events}
''',
}
# The same words in both languages.
REQUESTS = {"other_customer": "http('https://allowed.example/', {'headers': {'Host': 'evil.example'}})", "two_headers": "http('https://allowed.example/', {'headers': {'x-a': 'b\\nhost: evil.example'}})",
            "no_token": "http('https://keyed.example/', {})"}
SOURCE_HOSTILE = {
    "js": {"loop": "while (true) {}", "memory": "const a = []; for (;;) a.push(new Uint8Array(1e7));", "other_host": "http('https://evil.example/', {})",
           "plain_http": "http('http://allowed.example/', {})", "program": "mcp('/bin/sh', 'x', {})", **REQUESTS},
    "py": {"loop": "while True:\n        pass", "memory": "a = []\n    while True:\n        a.append(bytearray(10000000))", "other_host": "http('https://evil.example/', {})",
           "plain_http": "http('http://allowed.example/', {})", "program": "mcp('/bin/sh', 'x', {})", "file": "open('/etc/passwd')", **REQUESTS},
}
SAID = {"loop": "steps", "other_host": "requests to evil.example are not allowed", "plain_http": "only https", "program": "is not a program",
        "other_customer": "bad header", "two_headers": "bad header", "no_token": "there is no token at ",
        "memory": {"js": "out of memory", "py": "MemoryError"}, "file": "EPERM"}


def sources(d):
    """A poll source finds the same in each language, with the input checked, and one that misbehaves fails and reaches nothing."""
    (d.dir / "tack/access").mkdir(parents=True)
    (d.dir / "tack/access/feed.json").write_text(json.dumps({"sites": {"allowed.example": {}, "keyed.example": {"token": "missing"}}, "settings": {"site": " here"}}))
    folder = d.config / "sources"
    folder.mkdir(parents=True)
    found = {}
    for language, text in TICKS.items():
        # Each its own, or they would share what they keep.
        kind = f"ticks-{language}"
        (folder / f"{kind}.{language}").write_text(text)
        runs = []
        for state in "{}", '{"cursor":{"seen":1}}':
            got = d.run("try-source", "--source", kind, "--input", '{"n":2,"every":30}', "--state", state, "--now", "2027-01-01T10:00:00Z")
            assert got.returncode == 0, (language, got)
            runs.append(json.loads(got.stdout))
        for inputs, why in ('{"n":"x"}', "it needs n (number)"), ('{"m":1}', "it has no field m"), ('{"n":1,"every":3}', "every is a number"):
            got = d.run("try-source", "--source", kind, "--input", inputs)
            assert got.returncode == 1 and why in got.stderr, (language, got)
        found[language] = runs
        (folder / f"{kind}.{language}").unlink()
    assert found["js"] == found["lua"] == found["py"], found
    assert [len(r["events"]) for r in found["py"]] == [2, 1] and found["py"][0]["events"][0]["summary"] == "tick 1 of 2 here", found
    print("ok one poll source in Lua, JavaScript and Python finds the same, and its input is checked the same")

    for language, cases in SOURCE_HOSTILE.items():
        for name, body in cases.items():
            text = f"function poll(input, cursor, now) {{ {body} }}" if language == "js" else f"def poll(input, cursor, now):\n    {body}\n"
            (folder / f"{name}.{language}").write_text(text)
            got = d.run("try-source", "--source", name, "--input", "{}")
            said = SAID.get(name, "")
            said = said.get(language) if isinstance(said, dict) else said
            assert got.returncode == 1 and "script_failed" in got.stderr and said in got.stderr, (language, name, got)
            (folder / f"{name}.{language}").unlink()
    print(f"ok {sum(map(len, SOURCE_HOSTILE.values()))} hostile sources in JavaScript and Python each fail with their reason")


HEARS = {
    "js": "function source(ctx, state) {\n  for (;;) {\n    const line = ctx.receive();\n    state.n = (state.n ?? 0) + 1;\n    ctx.emit({ id: String(state.n), summary: 'js ' + line });\n  }\n}\n",
    "py": "def source(ctx, state):\n    while True:\n        line = ctx.receive()\n        state['n'] = state.get('n', 0) + 1\n        ctx.emit({'id': str(state['n']), 'summary': 'py ' + line})\n",
}


def watched(d):
    """In the daemon, a source that waits for lines is told each, and keeps its state between them."""
    folder = d.config / "sources"
    folder.mkdir(parents=True)
    try:
        for language, text in HEARS.items():
            (folder / f"hears-{language}.{language}").write_text(text)
            assert d.run("watch", "--name", language, "--source", f"hears-{language}").returncode == 0
        for line in "one", "two":
            for language in HEARS: assert d.run("send", "--name", language, "--line", line).returncode == 0
            time.sleep(0.5)
        end = time.time() + 30
        while len(said := [l for l in d.run("events").stdout.splitlines() if " one" in l or " two" in l]) < 4:
            assert time.time() < end, (said, d.run("watching").stdout)
            time.sleep(0.2)
        assert sorted(said) == sorted(f'{l} "{n}": {l} {line} [kept]' for l in HEARS for n, line in ((1, "one"), (2, "two"))), said
    finally:
        run(["pkill", "-f", f"^{d.bin}"])
    print("ok a source in JavaScript and in Python that waits for lines hears each, and keeps its state")


# Words that only each engine has.
MARKS = {"js": b"Maximum call stack size exceeded", "py": b"MemoryError"}


def has(program, language="js"): return MARKS[language] in Path(program).read_bytes()


# A plugin with two folders, whose languages its manifest says.
SCRIPTS = '''namespace two

/// The scripts that count
@derive(tack.ReadTool)
pub fn scripts() -> str needs { runtime.Scripts } fails { tack.Refused } {
    let rows: Vec<str> = []
    for inner in [scripts.one, scripts.two] { for s in inner.all("")? { rows.push(s.path.clone()) } }
    std.text.join(rows, "\\n")
}
'''
SAY = '''namespace two

/// What a script of the second folder answers to a hook
@derive(tack.ReadTool)
pub fn say(name: str, input: str) -> str needs { std.Log, runtime.Scripts } fails { tack.Refused } {
    let seen = tack.Hook { tool: "shell", folder: "/work", turns: 2, nudged: true, input: std.json.Value.parse(input) ?? fail tack.refuse("", "not JSON") }
    provide { runtime.NoFunctions } { runtime.ask(scripts.two.nearest(name, "")?, [], "main", seen, [])?.said.encode() }
}
'''
FILES = {"one/a.lua": "function main() return 'a' end", "one/b.js": "function main() { return 'b' }", "one/c.py": "def main(): return 'c'",
         "two/d.py": "def main(ctx, given): return 'd'", "two/e.lua": "function main() return 'e' end", "two/f.js": "function main() { return 'f' }"}


def engines(tmp):
    """A plugin has the engines of the languages its manifest names, and no other: not for a mention in the code. Each
    folder is read in its own languages only. A download that is not what was pinned is refused, as is a computer with no
    pinned tools."""
    assert not any(has(OUT / name, l) for name in ("gate", "feed", "files", "todos", "tack") for l in MARKS)
    tmp = Path(tmp)
    folder = tmp / "two"
    for path, text in FILES.items():
        (folder / path).parent.mkdir(parents=True, exist_ok=True)
        (folder / path).write_text(text + "\n")
    (tmp / "config/two/two").mkdir(parents=True)
    (tmp / "config/two/two/g.py").write_text("def main(ctx, seen): return [seen['tool'], seen['folder'], seen['input'], seen['result'], seen['turns'], seen['nudged']]\n")
    (tmp / "config/two/two/h.js").write_text("function main() { return 'h' }\n")
    env = dict(os.environ, HOME=str(tmp), XDG_CONFIG_HOME=str(tmp / "config"), TACK_HOME=str(tmp / "tack"))
    mention = "\n// runtime.js() and runtime.py() are only mentioned here.\nconst SAID: str = \"runtime.js() runtime.py()\"\n"
    (folder / "scripts.tool.blood").write_text(SCRIPTS + mention)
    (folder / "say.tool.blood").write_text(SAY)

    def made(**scripts):
        """The plugin with these languages, and only the files in them, since any other is refused."""
        (folder / "manifest.json").write_text(json.dumps({"about": "Two folders", "scripts": scripts}))
        for path, text in FILES.items():
            inner, ending = path.split("/")[0], path.split(".")[1]
            (folder / path).unlink(missing_ok=True)
            if ending in scripts[inner]: (folder / path).write_text(text + "\n")
        return build(folder, tmp / "home")

    assert (got := made(one=["lua"], two=["py"])).returncode == 0, got
    (folder / "one/b.js").write_text(FILES["one/b.js"])
    got = build(folder, tmp / "home")
    assert got.returncode == 1 and 'one/b.js would be left out; add "js" to "one"' in got.stderr, got
    for one, two, want in (["lua", "js"], ["py"], ["js", "py"]), (["js"], ["lua"], ["js"]), (["lua"], ["lua"], []):
        got = made(one=one, two=two)
        assert got.returncode == 0, got
        program = folder / "build/two"
        assert [l for l in MARKS if has(program, l)] == want, (one, two)
        said = run([program, "scripts"], env=env, capture_output=True, text=True).stdout.splitlines()
        ours = [f"two's own {p}" for p in FILES if p.split(".")[1] in {"one": one, "two": two}[p.split("/")[0]]]
        yours = [f"{tmp}/config/two/two/{n}" for n in ("g.py", "h.js") if n.split(".")[1] in two]
        assert sorted(said) == sorted(ours + yours), (one, two, said)
    print("ok a plugin has just the engines its manifest names, each folder reads its own languages, and a script in another is refused")

    assert (got := made(one=["lua"], two=["py"])).returncode == 0, got
    say = lambda given: run([folder / "build/two", "say", "g", given], env=env, capture_output=True, text=True)
    said = say('{"command":"ls"}')
    assert said.returncode == 0 and json.loads(said.stdout) == ["shell", "/work", {"command": "ls"}, None, 2, True], said
    # As deep as can be read, so that it is too deep inside a hook.
    said = say("[" * 128 + "]" * 128)
    assert said.returncode == 1 and "too large or too deep" in said.stderr, said
    print("ok a Python script of the person's gets a hook's fields, and a hook that is too deep is refused")

    (tmp / "dl").mkdir()
    for system in "arm64-macos", "arm64-linux", "x86_64-linux": (tmp / f"dl/wasi-sdk-35.0-{system}.tar.gz").write_text("not it")
    got = run(["sh", HERE / "lib/plugins/runtime/native/make.sh", tmp], capture_output=True, text=True, timeout=60)
    assert got.returncode == 1 and "has checksum" in got.stderr and len(list((tmp / "dl").iterdir())) == 2, got
    (tmp / "bin").mkdir()
    (tmp / "bin/uname").write_text('#!/bin/sh\ncase $1 in -s) echo Darwin ;; -m) echo x86_64 ;; *) echo Darwin x86_64 ;; esac\n')
    (tmp / "bin/uname").chmod(0o755)
    got = run(["sh", HERE / "lib/plugins/runtime/native/make.sh", tmp], env=dict(os.environ, PATH=f"{tmp}/bin:{os.environ['PATH']}"), capture_output=True, text=True, timeout=60)
    assert got.returncode == 1 and "no JavaScript and Python engines for Darwin x86_64" in got.stderr, got
    print("ok a changed download or an unpinned computer fails")


with tempfile.TemporaryDirectory(dir="/tmp") as tmp: engines(tmp)
with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    gate = plugin(tmp, "gate")
    assert has(gate)
    rules(Home(tmp, gate))
with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    feed = plugin(tmp, "feed")
    assert has(feed)
    sources(Home(tmp, feed))
    with tempfile.TemporaryDirectory(dir="/tmp") as again: watched(Home(again, feed))