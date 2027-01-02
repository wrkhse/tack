"""What programs write down of what they do, and what `logs` shows of it.

    python3 lib/tests/traces.py <folder from build.sh>
"""
import datetime, fcntl, json, os, shutil, socket, statistics, sys, tempfile, threading, time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Timer
from subprocess import DEVNULL, PIPE, Popen, run

OUT = Path(sys.argv[1]).resolve()
SECRET = "sekret-1234567"


class Home:
    def __init__(self, tmp):
        self.at, self.work = Path(tmp) / "h", Path(tmp) / "w"
        (self.at / "tokens").mkdir(parents=True, mode=0o700)
        self.at.chmod(0o700)
        self.work.mkdir()
        (self.at / "tokens/axiom").write_text(SECRET + "\n")
        self.env = {"PATH": os.environ["PATH"], "HOME": tmp, "TACK_HOME": str(self.at)}

    def __call__(self, program, *args, given=None, code=0):
        got = run([OUT / program, *args], input=given, env=self.env, cwd=self.work, capture_output=True, text=True, timeout=60)
        assert got.returncode == code, got
        return got.stdout

    def hook(self, command, session="ses", cwd=None):
        return self("gate", "hook", "claude", "PreToolUse", given=json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}, "session_id": session, "cwd": str(cwd or self.work)}))

    def files(self): return sorted((self.at / "traces").glob("*.jsonl"))
    def lines(self): return [json.loads(l) for f in self.files() for l in f.read_text().splitlines()]


def together(h):
    # Linux takes no argument this large.
    def one(n): h("files", "call", given=json.dumps({"tool": "write_file", "args": json.dumps({"path": f"f{n}", "content": str(n) * 90000})}))
    with ThreadPoolExecutor(20) as pool: list(pool.map(one, range(100, 200)))
    traces = {}
    for l in h.lines(): traces.setdefault(l["trace"], []).append(l)
    assert len(traces) == 100 and all([l["step"] for l in t] == ["start", "write", "end"] for t in traces.values())
    first = next(iter(traces.values()))[0]
    assert first["bytes"] > 270000 and len(first["input"].encode()) < 66000 and "bytes)" in first["input"][-20:], "a large input is cut, and says so"
    print("ok 100 calls, 20 at once: no line lost or mixed, and large inputs are cut")


def shows(h):
    h.hook(f"git push {SECRET}")
    h("files", "read-text-file", "--path", "../out", code=1)
    for args in ["logs"], ["logs", "--json"], ["logs", "--full"]:
        assert SECRET not in h("tack", *args) and "[axiom]" in h("tack", *args), args
    assert "git push" in h("gate", "logs") and "read_text_file" not in h("gate", "logs"), "a plugin shows its own"
    bad = h("tack", "logs", "--problems")
    assert "fs_denied" in bad and "git push" not in bad, bad
    ident = next(l for l in h("tack", "logs").splitlines() if "git push" in l).split()[2]
    one = h("files", "logs", ident, "--full")
    assert "before shell in claude, session ses" in one and '"command":"git push [axiom]"' in one and SECRET not in one, one
    assert [json.loads(l)["code"] for l in h("tack", "logs", "--json", "--problems").splitlines()] == ["fs_denied"] * 2
    assert h("tack", "logs", ident, "--json", "--problems") == ""
    assert "nothing was recorded" in h("tack", "logs", "ffffffffffff")
    assert "nothing" not in h("tack", "logs", "ffffffffffff", "--json"), "only JSON"
    (h.work / "note").write_text("seven..")
    run([OUT / "files", "read-text-file", "--path", "note"], env=dict(h.env, TACK_WORKSPACE=f"|sleep 0.3; exec {OUT}/files reach ."), cwd=h.work, check=True, capture_output=True)
    read, end = h.lines()[-2:]
    assert (read["step"], read["bytes"], end["step"], end["bytes"], end["output"]) == ("read", 7, "end", 7, "seven..") and 300 <= end["ms"] < 5000, (read, end)
    (h.work / "large").write_text("z" * 90000)
    h("files", "read-text-file", "--path", "large")
    assert h.lines()[-1]["bytes"] == 90000 and h.lines()[-1]["output"].endswith("… (90000 bytes)")
    print("ok logs: all or one, its problems, and never a token")


def hides(h):
    """However a token was written, and wherever it was cut."""
    odd = 'ab"cd/ef-12345678'
    (h.at / "tokens/odd").write_text(odd)
    call = lambda args: run([OUT / "files", "call"], input=json.dumps({"tool": "read_text_file", "args": args}), env=h.env, cwd=h.work, capture_output=True, text=True, timeout=60)
    call('{"path": "x\\u0061b\\"cd\\/ef-12345678"}')
    call('{"path": "x\\u0061b\\"cd\\/ef-12345678' + "p" * 66000 + '"}')
    call(json.dumps({"path": "p" * 60 + SECRET}))
    call(json.dumps({"path": "q" * (65536 - len('{"path": "') - 9) + SECRET}))
    for args in ["logs"], ["logs", "--json"], ["logs", "--problems"], *(["logs", l["trace"], "--full"] for l in h.lines()[-12:]):
        got = h("tack", *args)
        assert not any(part in got for part in (SECRET[:6], "cd/ef", "cd\\/ef", "12345678")), (args, got[-3000:])
    (h.at / "tokens/odd").chmod(0)
    h("tack", "logs", code=1)
    (h.at / "tokens/odd").chmod(0o600)
    run([OUT / "files", "call"], input=json.dumps({"tool": "read_text_file", "args": '{"path": "x"}', "by": {"harness": "\x1b[2J" + SECRET, "session": SECRET, "id": "i"}}), env=h.env, cwd=h.work, capture_output=True, text=True)
    for args in ["logs"], ["logs", "--json"], ["logs", h.lines()[-1]["trace"]]:
        assert "\x1b" not in h("tack", *args) and SECRET not in h("tack", *args), args
    print("ok a token is hidden however it was written, and also a part of one")


def failed(h):
    """What went wrong before or after the plugin's own part is there too."""
    run([OUT / "files", "read-text-file", "--path", "x"], env=dict(h.env, TACK_WORKSPACE="/nowhere"), cwd=h.work, capture_output=True)
    assert "no_workspace" in h("tack", "logs", "--problems").splitlines()[-1]


def stopped(h):
    far = h.work / "far.py"
    far.write_text("import time\ntime.sleep(60)\n")
    p = Popen([OUT / "files", "call"], stdin=PIPE, stdout=DEVNULL, env=dict(h.env, TACK_WORKSPACE=f"|exec {sys.executable} {far}"), cwd=h.work)
    p.stdin.write(json.dumps({"tool": "read_text_file", "args": '{"path": "never-ends"}'}).encode()); p.stdin.close()
    time.sleep(1); p.kill(); p.wait()
    assert any("no end" in l and "never-ends" in l for l in h("tack", "logs", "--problems").splitlines()), h("tack", "logs")
    assert any(json.loads(l)["code"] == "no_end" for l in h("tack", "logs", "--problems", "--json").splitlines())
    print("ok a call that was stopped halfway shows as no end")


def follows(h):
    p = Popen([OUT / "tack", "logs", "--follow"], stdout=PIPE, env=h.env, cwd=h.work, text=True)
    late = Timer(10, p.kill)
    late.start()
    try:
        time.sleep(1)
        h.hook("echo while-following")
        while "while-following" not in (line := p.stdout.readline()): assert line, "it said nothing in time"
    finally: late.cancel(); p.kill()
    print("ok logs --follow shows a call as it comes")


def ages(h):
    today = h.files()[-1]
    day = lambda n: h.at / "traces" / (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=n)).strftime("%Y-%m-%d.jsonl")
    for n in 1, 6, 8, 30: day(n).write_text("")
    with open(day(5), "wb") as f: f.truncate(1_000_000_001)
    today.unlink()
    h.hook("echo first of the day")
    assert h.files() == [day(1), today], h.files()
    line = dict(h.lines()[0], plugin="todos", at=1)
    day(3).write_text(json.dumps(line, separators=(",", ":")) + "\n"); day(2).write_text("")
    assert "todos" in h("todos", "logs"), "a plugin's last call can be days ago"
    with open(today, "ab") as f: f.truncate(500_000_001); f.write(b"\n")
    h.hook("echo no room")
    with open(today, "rb") as f: f.seek(500_000_002); last = [json.loads(l) for l in f]
    assert [(l["step"], l["input"], l["output"]) for l in last] == [("start", "", ""), ("end", "", "")], last
    today.unlink()
    print("ok old days go, and the oldest first when all are too large")


def kept(h):
    """traces.json says how long they stay, and how much they take."""
    day = lambda n: h.at / "traces" / (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=n)).strftime("%Y-%m-%d.jsonl")
    for f in h.files(): f.unlink()
    (h.at / "traces.json").write_text(json.dumps({"days": 5, "megabytes": 1}))
    day(1).write_text(""); day(2).write_text("x" * 600_000); day(6).write_text("")
    h.hook("echo kept")
    assert h.files()[:-1] == [day(1)], h.files()
    (h.at / "traces.json").unlink(); day(1).unlink()
    print("ok traces.json sets the days and megabytes kept")


def unwritable(h):
    for f in h.files(): f.unlink()
    (h.at / "traces").chmod(0o500)
    try:
        h.hook("echo x")
        got = h("files", "write-file", "--path", "never", "--content", "x", code=1)
        assert not got and not (h.work / "never").exists(), got
    finally: (h.at / "traces").chmod(0o700)
    print("ok without a place to write, hooks go on and files stay closed")



def hooks(h):
    """The person's own hook files, a project's, broken ones, and what they write to logs."""
    config = Path(h.env["HOME"]) / ".config/tack/hooks"
    config.mkdir(parents=True)
    good = json.dumps([
        {"when": {"tool": "shell", "text": "echo json-user"}, "then": {"refuse": "not from json"}},
        {"when": {"tool": "shell", "input": "inputs-match"}, "then": {"refuse": "input matched"}},
        {"when": {"tool": "shell", "pattern": "echo\\s+allow"}, "then": {"allow": "fine"}},
    ])
    (config / "agent.before.json").write_text(good)
    (config / "agent.before.lua").write_text('function answer(ctx, seen)\n  if seen.tool == "shell" and seen.input.command == "echo lua-user" then return { refuse = "not from lua" } end\nend\n')
    said = h.hook("echo json-user")
    assert '"permissionDecision":"deny"' in said and "not from json" in said, said
    said = h.hook("echo inputs-match")
    assert '"permissionDecision":"deny"' in said and "input matched" in said, said
    said = h.hook("echo lua-user")
    assert '"permissionDecision":"deny"' in said and "not from lua" in said, said
    said = h.hook("echo allow me")
    assert '"permissionDecision":"allow"' in said and "deny" not in said, said
    logs = h("tack", "logs")
    assert logs.count("answer agent.before") >= 2 and "refused" in logs, logs

    (config / "agent.before.lua").write_text("function answer(ctx, seen")
    assert "not from json" in h.hook("echo json-user"), "a broken file does not stop another"
    said = h.hook("echo lua-user")
    assert "permissionDecision" not in said and "agent.before.lua" in said, "a broken file is ignored and reported"
    broken = [json.loads(l) for l in h("tack", "logs", "--json", "--problems").splitlines()
              if "agent.before.lua" in json.loads(l).get("output", "")]
    assert any(l["plugin"] == "tack" and l["code"] == "problem" and "answer agent.before" == l["call"] for l in broken), broken
    (config / "agent.before.lua").unlink()
    (config / "agent.before.json").write_text("[" + good)
    said = h.hook("echo json-user")
    assert "permissionDecision" not in said and "agent.before.json" in said, "a broken JSON file is ignored and reported"
    (config / "agent.before.json").write_text(good)

    project = h.work
    (project / ".git").mkdir()
    inner = project / "inner"
    (inner / ".tack/hooks").mkdir(parents=True)
    (project / ".tack/hooks").mkdir(parents=True)
    (project / ".tack/hooks/agent.before.lua").write_text('function answer(ctx, seen)\n  if seen.tool == "shell" and seen.input.command == "echo project" then return { refuse = "from project" } end\nend\n')
    (project / ".tack/hooks/agent.before.json").write_text(json.dumps([
        {"when": {"tool": "shell", "text": "echo json-user"}, "then": {"refuse": "from project"}},
    ]))
    for folder in project, inner:
        said = h.hook("echo project", cwd=folder)
        assert '"permissionDecision":"deny"' in said and "from project" in said, said
    said = h.hook("echo json-user")
    assert "not from json" in said and "from project" not in said, "a project cannot override the person's file"
    (project / ".git").rmdir()
    assert h.hook("echo project", cwd=inner) == "" and "from project" in h.hook("echo project"), "with no repository, only the folder itself counts"
    print("ok the person's Lua and JSON hook files answer agent.before; a broken one is ignored and reported; a project adds answers and cannot replace the person's")

def own(h):
    """What an author writes with std.Log, and what Lua prints, under the call or hook it was in."""
    chatty = h.work / "chatty"
    shutil.copytree(Path(__file__).resolve().parent / "fixtures/chatty", chatty, ignore=shutil.ignore_patterns("build"))
    run([OUT / "tack", "build", str(chatty)], env=dict(os.environ, TACK_HOME=str(h.at.parent / "tack-build")), check=True, capture_output=True)
    program = chatty / "build/chatty"
    assert run([program, "hello"], env=h.env, cwd=h.work, capture_output=True, text=True).stdout.strip() == "hi"
    said = [l for l in h.lines() if l["step"] == "said"]
    assert [(l["plugin"], l["call"], l["about"], l["output"]) for l in said] == [("chatty", "hello", "warn", "hello was called times=1")], said
    one = h("tack", "logs", said[0]["trace"])
    assert one.splitlines()[2] == "  warn  hello was called times=1" and one.splitlines()[3].startswith("  end"), one

    config = Path(h.env["HOME"]) / ".config/tack/hooks"
    config.mkdir(parents=True, exist_ok=True)
    (config / "agent.before.lua").write_text('function answer(ctx, seen)\n  print("lua saw " .. seen.tool)\nend\n')
    run([program, "hook", "claude", "PreToolUse"], input=json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1", "tool_input": {"command": "ls"}, "session_id": "ses", "cwd": str(h.work)}), env=h.env, cwd=h.work, check=True, capture_output=True, text=True)
    (config / "agent.before.lua").unlink()
    said = [l for l in h.lines() if l["step"] == "said"][1:]
    assert [(l["plugin"], l["call"], l["about"], l["output"]) for l in said] == [("chatty", "before shell", "info", "chatty saw shell"), ("tack", "answer agent.before", "info", "lua saw shell")], said
    assert said[0]["trace"] == said[1]["trace"], "the hook and the person's file are one trace"
    shown = h("tack", "logs", said[0]["trace"], "--full")
    assert "  info  chatty saw shell" in shown and "  info  lua saw shell" in shown and "out: lua" not in shown, shown
    print("ok an author's std.Log lines and Lua's print are under the call or hook they were in")

class Place:
    """A tiny OTLP server that keeps what it is sent."""
    def __init__(self, port=0):
        self.got = []
        got = self.got
        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                got.append((self.path, dict(self.headers), self.rfile.read(int(self.headers["content-length"])).decode()))
                self.send_response(200); self.end_headers(); self.wfile.write(b"{}")
            def log_message(self, *_): pass
        self.server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
        self.port = self.server.server_address[1]
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def spans(self):
        return [s for _, _, body in self.got for r in json.loads(body)["resourceSpans"] for sc in r["scopeSpans"] for s in sc["spans"]]

    def close(self): self.server.shutdown(); self.server.server_close()


def until(done, what, seconds=20):
    end = time.time() + seconds
    while not done():
        assert time.time() < end, what
        time.sleep(0.2)


def free_port():
    with socket.socket() as s: s.bind(("127.0.0.1", 0)); return s.getsockname()[1]


def ended(h):
    """Without a place to send to, the sender ends."""
    (h.at / "traces.json").unlink()
    def free(lock):
        try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB); return True
        except BlockingIOError: return False
    with open(h.at / "traces/send.lock") as lock: until(lambda: free(lock), "the sender ends")


def settings(h, *send):
    (h.at / "traces.json").write_text(json.dumps({"send": list(send)}))


def two(h, n):
    """One call that a hook and a tool of two plugins take part in."""
    run([OUT / "gate", "hook", "claude", "PreToolUse"], input=json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": f"echo {SECRET} two-{n}"}, "tool_use_id": f"use-{n}", "session_id": "ses", "cwd": str(h.work)}), env=h.env, cwd=h.work, capture_output=True, text=True, check=True)
    (h.work / "inside.txt").write_text("words-inside " + SECRET)
    h("files", "call", given=json.dumps({"tool": "read_text_file", "args": json.dumps({"path": "inside.txt"}), "by": {"harness": "claude", "session": "ses", "id": f"use-{n}"}}))


def sends(h):
    place = Place()
    try:
        settings(h, {"to": "otlp", "url": f"http://127.0.0.1:{place.port}", "token": "axiom", "headers": {"x-axiom-dataset": "tack"}})
        two(h, 1)
        until(lambda: {s["name"] for s in place.spans()} >= {"before shell", "read_text_file", "read"}, "the spans arrive")
        trace = next(s["traceId"] for s in place.spans() if s["name"] == "read_text_file")
        ours = [s for s in place.spans() if s["traceId"] == trace]
        assert {s["name"] for s in ours} == {"before shell", "read_text_file", "read"}, ours
        plugins = {a["value"]["stringValue"] for s in ours for a in s["attributes"] if a["key"] == "tack.plugin"}
        assert plugins == {"gate", "files"}, plugins
        path, headers, _ = place.got[0]
        assert path == "/v1/traces" and headers["authorization"] == f"Bearer {SECRET}" and headers["x-axiom-dataset"] == "tack", (path, headers)
        bodies = "".join(body for _, _, body in place.got)
        for never in SECRET, "two-1", "inside.txt", "words-inside", str(h.work), "echo", "hello was called", "saw shell":
            assert never not in bodies, never
        print("ok one call across two plugins reaches an OTLP place as one trace, with nothing of what went in or came out")

        heard = h.work / "heard.jsonl"
        program = h.work / "alerts"
        program.write_text(f"#!/bin/sh\ncat >> {heard}\n")
        program.chmod(0o700)
        settings(h, {"to": "program", "run": [str(program)], "level": "error"})
        h.hook("echo fine")
        h("files", "read-text-file", "--path", "../out", code=1)
        until(lambda: heard.exists() and "fs_denied" in heard.read_text(), "the program hears the failure")
        lines = [json.loads(l) for l in heard.read_text().splitlines()]
        assert lines and all(l["code"] not in ("", "refused") and l["step"] == "end" for l in lines), lines
        assert not ({"input", "output", "folder", "about"} & set(lines[0])), lines[0]
        print("ok a program hears only the lines of its level")
    finally: place.close()


def unsent(h):
    """A place whose token is missing, or whose header could take the token elsewhere, is sent nothing, and logs says why."""
    place = Place()
    try:
        url = f"http://127.0.0.1:{place.port}"
        for more, why in ({"token": "missing"}, f"there is no token at {h.at}/tokens/missing"), ({"token": "../tokens/axiom"}, "there is no token at"), ({"headers": {"Host": "x"}}, "bad header Host"), ({"headers": {"x-a": "b\nhost: x"}}, "bad header x-a"):
            settings(h, {"to": "otlp", "url": url, **more})
            h.hook("echo unsent")
            until(lambda: why in h("tack", "logs"), why)
        assert not place.got, place.got
    finally: place.close()
    ended(h)
    (h.at / "traces/sent.json").unlink()
    print("ok a place without its token, or with a bad header, is sent nothing, and logs says why")


def down(h):
    port = free_port()
    settings(h, {"to": "otlp", "url": f"http://127.0.0.1:{port}"})
    for n in range(3): h.hook(f"echo while-down-{n}")
    until(lambda: "is behind since" in h("tack", "logs"), "logs says the place is behind")
    assert "cannot be reached" in h("tack", "logs")
    place = Place(port)
    try:
        until(lambda: sum(s["name"] == "before shell" for s in place.spans()) >= 3, "what waited arrives", 90)
        until(lambda: "is behind" not in h("tack", "logs"), "it is no longer behind")
    finally: place.close()
    ended(h)
    print("ok a place that was down gets all it missed, and logs said why it was behind")


def late(h):
    """A place added later gets the days still kept, oldest first, and each line once."""
    day = lambda n: h.at / "traces" / (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=n)).strftime("%Y-%m-%d.jsonl")
    end = next(l for l in h.lines() if l["step"] == "end" and l["plugin"] == "gate")
    old = lambda name, n: json.dumps(dict(end, call=name, trace=f"{n:032x}"), separators=(",", ":")) + "\n"
    day(30).write_text(old("too old", 1))
    day(1).write_text(old("yesterday one", 2) + old("yesterday two", 3))
    place = Place()
    try:
        settings(h, {"to": "otlp", "url": f"http://127.0.0.1:{place.port}"})
        h.hook("echo today")
        until(lambda: "before shell" in [s["name"] for s in place.spans()][-1:] and len(place.spans()) > 3, "today's arrives")
        time.sleep(2)
        names = [s["name"] for s in place.spans()]
        assert names[:2] == ["yesterday one", "yesterday two"] and "too old" not in names, names[:5]
        kept = [l for f in h.files() if f != day(30) for l in map(json.loads, f.read_text().splitlines()) if l["step"] != "start"]
        assert len(names) == len(kept), (len(names), len(kept))
    finally: place.close()
    ended(h)
    day(1).unlink(); day(30).unlink()
    print("ok a place added later gets the days still kept, oldest first, each line once")


def quick(h):
    """A hook is at most 2 ms slower with sending configured, and with the place down. The three take turns, so a busy machine slows all alike."""
    place = Place()
    homes = [Home(h.at / f"quick-{n}") for n in range(3)]
    settings(homes[1], {"to": "otlp", "url": f"http://127.0.0.1:{place.port}"})
    settings(homes[2], {"to": "otlp", "url": f"http://127.0.0.1:{free_port()}"})
    took = [[], [], []]
    for n in range(60):
        for i, one in enumerate(homes):
            began = time.perf_counter(); one.hook(f"echo timed {n}"); took[i].append(time.perf_counter() - began)
    without, up, downed = (statistics.median(t[10:]) * 1000 for t in took)
    place.close()
    for one in homes[1:]: ended(one)
    print(f"ok a hook takes {without:.1f} ms, {up:.1f} ms when sending and {downed:.1f} ms when the place is down")
    assert up - without <= 2 and downed - without <= 2, (without, up, downed)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        h = Home(tmp)
        for part in together, shows, hides, failed, stopped, follows, ages, kept, unwritable, hooks, own, sends, unsent, down, late, quick: part(h)
