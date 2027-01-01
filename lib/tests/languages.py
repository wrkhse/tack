"""Rules and sources in JavaScript and Python do what the same ones in Lua do, within the same limits.

    python3 lib/tests/languages.py <folder from build.sh>
"""
import json, os, shutil, subprocess, sys, tempfile, time
from pathlib import Path
from subprocess import run

HERE = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]).resolve()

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
        "loop": ("while (true) {}", "steps"), "memory": ("let s = 'x'; while (true) s += s;", ""),
        "many": ("const a = []; for (;;) a.push('x'.repeat(1e6) + a.length);", ""),
        "regex": ("return /^(a+)+$/.test('a'.repeat(40) + 'b');", "steps"), "pattern": ("matches('(a*)*b', 'a'.repeat(30000));", "too slow"),
        "deep": ("const f = () => 1 + f(); return f();", ""), "error": ("throw new Error('no');", "no"), "type": ("return [1];", ""),
        "host": ("return [require, process, std, os, fetch, XMLHttpRequest].length;", "is not defined"),
    },
    "py": {
        "loop": ("while True:\n        pass", "steps"), "memory": ("s = 'x'\n    while True:\n        s += s", ""),
        "many": ("a = []\n    while True:\n        a.append('x' * 1000000 + str(len(a)))", ""),
        "regex": ("import re\n    return re.match('^(a+)+$', 'a' * 40 + 'b')", "steps"), "pattern": ("matches('(a*)*b', 'a' * 30000)", "too slow"),
        "deep": ("def f():\n        return 1 + f()\n    return f()", ""), "error": ("raise ValueError('no')", "no"), "type": ("return [1]", ""),
        "file": ("return open('/etc/passwd').read()", ""), "os": ("import os\n    return os.listdir('/')", "no module named 'os'"),
        "sys": ("import sys\n    return sys.path", "no module named 'sys'"),
    },
}


class Home:
    def __init__(self, tmp, program):
        self.dir = Path(tmp).resolve()
        self.bin = str(OUT / program)
        self.config = self.dir / "config" / program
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
SOURCE_HOSTILE = {
    "js": {"loop": "while (true) {}", "memory": "let s = 'x'; while (true) s += s;", "other_host": "http('https://evil.example/', {})",
           "plain_http": "http('http://allowed.example/', {})", "program": "mcp('/bin/sh', 'x', {})"},
    "py": {"loop": "while True:\n        pass", "memory": "s = 'x'\n    while True:\n        s += s", "other_host": "http('https://evil.example/', {})",
           "plain_http": "http('http://allowed.example/', {})", "program": "mcp('/bin/sh', 'x', {})", "file": "open('/etc/passwd')"},
}
SAID = {"loop": "steps", "other_host": "requests to evil.example are not allowed", "plain_http": "only https", "program": "is not a program"}


def sources(d):
    """A poll source finds the same in each language, with the input checked, and one that misbehaves fails and reaches nothing."""
    (d.dir / "tack/access").mkdir(parents=True)
    (d.dir / "tack/access/sourcefed.json").write_text(json.dumps({"sites": {"allowed.example": {}}, "settings": {"site": " here"}}))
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
            assert got.returncode == 1 and "script_failed" in got.stderr and SAID.get(name, "") in got.stderr, (language, name, got)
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


def engines():
    """Only a program that runs JavaScript or Python has the engines, and a download that is not what was pinned is refused."""
    has = lambda name: b"it took more than %lld steps" in (OUT / name).read_bytes()
    assert has("chauffeur") and has("sourcefed") and not has("files") and not has("todos") and not has("tack")
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        (Path(tmp) / "dl").mkdir()
        for system in "arm64-macos", "arm64-linux", "x86_64-linux": (Path(tmp) / f"dl/wasi-sdk-35.0-{system}.tar.gz").write_text("not it")
        got = run(["sh", HERE / "lib/plugins/runtime/native/make.sh", tmp], capture_output=True, text=True, timeout=60)
        assert got.returncode == 1 and "has checksum" in got.stderr and len(list((Path(tmp) / "dl").iterdir())) == 2, got
    print("ok only plugins with JavaScript or Python scripts have the engines, and a changed download fails the build")


engines()
with tempfile.TemporaryDirectory(dir="/tmp") as tmp: rules(Home(tmp, "chauffeur"))
with tempfile.TemporaryDirectory(dir="/tmp") as tmp: sources(Home(tmp, "sourcefed"))
with tempfile.TemporaryDirectory(dir="/tmp") as tmp: watched(Home(tmp, "sourcefed"))
