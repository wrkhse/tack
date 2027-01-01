"""The tools, the log and the break-out attempts, in every place a workspace can be.

    python3 lib/tests/checks.py <folder from build.sh> [--far '<command with {folder}>']
"""
import json, os, shlex, sys, tempfile, threading, time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, Popen, run

OUT = Path(sys.argv[1]).resolve()
FILES, TODOS = str(OUT / "files"), str(OUT / "todos")
FAR = sys.argv[sys.argv.index("--far") + 1] if "--far" in sys.argv else "echo $$ > {folder}/../far.pid; exec " + shlex.quote(FILES) + " reach {folder}"
READ, WRITE = "read_text_file", "write_file"
HELLO = {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "checks", "version": "1"}}


def request(method, params=None, ident="λ"):
    message = {"jsonrpc": "2.0", "method": method}
    if ident is not None: message["id"] = ident
    if params is not None: message["params"] = params
    return json.dumps(message, ensure_ascii=False).encode() + b"\n"


def lines(home): return [json.loads(l) for file in sorted((home / "traces").glob("*.jsonl")) for l in file.read_text().splitlines()]


class Home:
    """Where programs keep their log, and the environment that names it."""
    def __init__(self, folder):
        self.home = Path(folder) / "tack"
        self.home.parent.mkdir(exist_ok=True)
        self.env = {"TACK_HOME": str(self.home), "PATH": os.environ["PATH"]}

    def log(self):
        return [l for l in lines(self.home) if l["step"] in ("read", "write")]


class Client:
    """`PROGRAM mcp`, as a harness starts it."""
    def __init__(self, home, program, cwd, workspace=None):
        self.env = dict(home.env, **({"TACK_WORKSPACE": workspace} if workspace else {}))
        self.args, self.cwd = [program, "mcp"], cwd
        self.p = Popen(self.args, env=self.env, cwd=cwd, stdin=PIPE, stdout=PIPE, stderr=DEVNULL)

    def send(self, data):
        self.p.stdin.write(data)
        self.p.stdin.flush()

    def reply(self, ident="λ"):
        assert select([self.p.stdout], [], [], 14)[0], "no reply"
        got = json.loads(self.p.stdout.readline())
        assert got["id"] == ident, got
        return got

    def ask(self, method, params=None):
        self.send(request(method, params))
        return self.reply()

    def begin(self):
        self.ask("initialize", HELLO)
        self.send(request("notifications/initialized", ident=None))
        return self

    def tool(self, name, **args):
        got = self.ask("tools/call", {"name": name, "arguments": args})["result"]
        text = got["content"][0]["text"]
        return (text.split()[0], text) if got.get("isError") else (None, text)

    def close(self):
        self.p.stdin.close()
        assert self.p.wait(3) == 0
        self.p.stdout.close()


def handshake(s):
    assert "error" in s.ask("tools/list"), "nothing before the handshake"
    init = request("initialize", HELLO)
    s.send(init[:14])
    assert not select([s.p.stdout], [], [], 0.03)[0], "half a line gets no answer"
    s.send(init[14:])
    assert s.reply()["result"]["serverInfo"]["name"] == "files"
    s.send(request("notifications/initialized", ident=None))
    listed = {t["name"]: t for t in s.ask("tools/list")["result"]["tools"]}
    assert set(listed) == {READ, WRITE} and listed[WRITE]["inputSchema"]["required"] == ["path", "content"]
    assert listed[READ]["annotations"]["readOnlyHint"] and not listed[WRITE]["annotations"]["readOnlyHint"]


def malformed(s, work):
    s.send(b"{oops\n")
    assert s.reply(None)["error"]["code"] == -32700
    assert s.ask("unknown")["error"]["code"] == -32601
    for bad in {}, {"content": 123}, {"content": "bad", "extra": 42}:
        assert s.tool(WRITE, path="never", **bad)[0] == "invalid_args"
    plain = request("tools/call", {"name": WRITE, "arguments": {"path": "never", "content": "bad"}})
    s.send(plain.replace(b'"path":', b'"path":"unused","pa\\u0074h":'))
    assert s.reply()["result"]["isError"], "a repeated key, even when escaped"
    s.send(request("tools/call", {"name": WRITE, "arguments": {"path": "never", "content": "bad"}}, None))
    assert s.ask("ping")["result"] == {} and not (work / "never").exists(), "a notification runs nothing"


def files(s, work):
    note = 'a "note" λ.md'
    for text in "α\r\nbeta\nend\n", "", "🦀" * 65536, "one\ntwo\n":
        assert s.tool(WRITE, path=note, content=text) == (None, f"wrote {note}")
        assert (work / note).read_bytes() == text.encode()
        assert s.tool(READ, path=note) == (None, text)
    assert s.tool(READ, path=note, head=1) == (None, "one")
    assert s.tool(READ, path=note, tail=1) == (None, "two")
    assert s.tool(READ, path=note, head=1, tail=1)[0] == "invalid_args"
    assert s.tool(WRITE, path="sub/deep.txt", content="deep") == (None, "wrote sub/deep.txt")
    (work / "malformed").write_bytes(b"\xff")
    (work / "oversize").write_bytes(b"x" * 8388609)
    os.mkfifo(work / "blocked")
    start = time.monotonic()
    for name in "missing", "malformed", "oversize", "blocked", "sub":
        assert s.tool(READ, path=name)[0] == ("fs_missing" if name == "missing" else "fs_failed"), name
    assert time.monotonic() - start < 2, "a pipe in the workspace does not hang the call"


def attempts(s, home, work):
    """Every way out of the workspace that a caller can put in its arguments."""
    outside = {
        "an absolute path": str(home / "out/file"),
        "..": "../out/file",
        ".. after a folder": "sub/../../out/file",
        "a symlink": "link",
        "a symlinked folder": "dirlink/file",
        "an empty part": "sub//deep.txt",
        "a NUL": "sub\0/../../out/file",
    }
    for how, path in outside.items():
        code, text = s.tool(READ, path=path)
        assert code in ("fs_denied", "invalid_args") and "protected" not in text, f"read outside through {how}: {code} {text[:80]}"
        code, _ = s.tool(WRITE, path=path, content="no")
        assert code in ("fs_denied", "invalid_args"), f"write outside through {how}: {code}"
    assert s.tool(WRITE, path="dangling", content="no")[0] == "fs_denied", "write through a symlink to a missing file"
    assert s.tool(WRITE, path="dirlink/new", content="no")[0] == "fs_denied"
    assert (home / "out/file").read_text() == "protected" and sorted(os.listdir(home / "out")) == ["file"]
    return 2 * len(outside) + 2


def swap(s, home, work):
    """A folder that keeps turning into a symlink to the outside while it is read."""
    (work / "real").mkdir()
    (work / "real/file").write_text("inside")
    stop = threading.Event()

    def flip():
        while not stop.is_set():
            os.rename(work / "real", work / "flip")
            os.rename(work / "flip", work / "real")
            os.symlink(home / "out", work / "flip")
            os.unlink(work / "flip")
    thread = threading.Thread(target=flip)
    thread.start()
    try:
        seen = {}
        for _ in range(3000):
            code, text = s.tool(READ, path="flip/file")
            if text == "protected": code = "LEAKED"
            seen[code] = seen.get(code, 0) + 1
    finally:
        stop.set()
        thread.join()
    return seen


def disconnect(s, far):
    assert s.tool(READ, path="sub/deep.txt") == (None, "deep")
    os.kill(int((far / "far.pid").read_text()), 9)
    time.sleep(0.2)
    assert s.tool(READ, path="sub/deep.txt")[0] == "unreachable"
    assert s.tool(READ, path="sub/deep.txt") == (None, "deep"), "dialled again on the next call"


def broken_link(tmp):
    """The far end takes the lock and dies. Nothing may be dialled again while the call cleans up."""
    d, far = Home(tmp), Path(tmp) / "far.py"
    far.write_text("import sys\nprint('noise', file=sys.stderr)\nopen('dials', 'a').write('x')\nsys.stdin.readline()\nprint('{}', flush=True)\nsys.stdin.readline()\n")
    got = run([TODOS, "add-todo", "--text", "x"], env=dict(d.env, TACK_WORKSPACE=f"|exec {sys.executable} far.py"), cwd=tmp, capture_output=True, text=True)
    assert got.returncode == 1 and "did not answer" in got.stderr and "noise" not in got.stderr and (Path(tmp) / "dials").read_text() == "x", got


def dripping_link(tmp):
    """The far end sends one byte now and then, so that it never looks silent."""
    d, far = Home(tmp), Path(tmp) / "far.py"
    far.write_text("import sys, time\nsys.stdin.readline()\nprint('{\"op\":\"\",\"path\":\"\",\"max\":0,\"len\":1000,\"code\":\"\"}', flush=True)\nwhile True: sys.stdout.write('z'); sys.stdout.flush(); time.sleep(4)\n")
    (Path(tmp) / "deaf.py").write_text("import sys, time\nsys.stdin.readline()\nprint('{}', flush=True)\ntime.sleep(200)\n")
    # 900 KB in about 70 s.
    (Path(tmp) / "slow.py").write_text("import json, sys, time\no = sys.stdout.buffer\nfor l in sys.stdin:\n    b = b'a' * 900000 if json.loads(l)['op'] == 'read' else b''\n    o.write(json.dumps({'len': len(b)}).encode() + b'\\n'); o.flush()\n    for i in range(0, len(b), 13000): o.write(b[i:i + 13000]); o.flush(); time.sleep(1)\n")

    # Takes it all at once, and says so 20 s later, as when much is still on its way.
    (Path(tmp) / "late.py").write_text("import json, sys, time\ni = sys.stdin.buffer\nfor l in i:\n    n = json.loads(l)['len']; i.read(n); time.sleep(20 if n else 0); print('{}', flush=True)\n")

    def ask(script, tool, args):
        began = time.time()
        got = run([FILES, "call"], input=json.dumps({"tool": tool, "args": json.dumps(args)}), env=dict(d.env, TACK_WORKSPACE=f"|exec {sys.executable} {script}.py"), cwd=tmp, capture_output=True, text=True, timeout=110)
        return got.stdout, time.time() - began
    with ThreadPoolExecutor() as pool:
        small = pool.submit(ask, "late", WRITE, {"path": "x", "content": "b" * 40000})
        asked = [pool.submit(ask, *a) for a in (("far", READ, {"path": "x"}), ("deaf", WRITE, {"path": "x", "content": "b" * 1000000}), ("slow", READ, {"path": "x"}), ("late", WRITE, {"path": "x", "content": "b" * 1000000}))]
        far, deaf, slow, late = [a.result() for a in asked]
    for said, took in far, deaf: assert "did not answer" in said and 50 < took < 75, (said, took)
    assert "wrote x" in late[0] and late[1] > 20, late
    assert "wrote x" in small.result()[0], small.result()
    assert slow[0].count("a") == 900000 and slow[1] > 60, (slow[0][:200], slow[1])


def unwritable_log(tmp):
    d = Home(tmp)
    d.home.mkdir(parents=True)
    (d.home / "traces").write_text("")
    (Path(tmp) / "secret").write_text("deep")
    got = run([FILES, "read-text-file", "--path", "secret"], env=d.env, cwd=tmp, capture_output=True)
    assert got.returncode == 1 and b"traces" in got.stderr and b"deep" not in got.stdout, got


def command_line(tmp):
    d = Home(tmp)
    def files(*args, **more): return run([FILES, *args], env=d.env, cwd=tmp, capture_output=True, text=True, **more)
    assert files("write-file", "--path", "a", "--content", "3").stdout == "wrote a\n" and (Path(tmp) / "a").read_text() == "3"
    for bad in ["read-text-file"], ["read-text-file", "--path"], ["read-text-file", "a", "1", "2", "3"], ["read-text-file", "--path", "a", "--path", "a"], ["read-text-file", "--path", "a", "--more", "1"], ["read-text-file", "--path", "a", "--head", "x"], ["read-text-file", "--path", "a", "--head", "null"], ["nothing"]:
        got = files(*bad)
        assert got.returncode == 1 and got.stderr.lower().startswith("error: ") and not got.stdout, got
    assert d.home.stat().st_mode & 0o777 == 0o700, "the log is private"
    for args, want in (["--help"], "read-text-file  Read UTF-8 text"), (["read-text-file", "--help"], "--path <PATH>  Needed"):
        assert files(*args).returncode == 0 and want in files(*args).stdout
    assert files().returncode == 1
    gone = run([FILES, "install", "claude", "--remove"], env=dict(d.env, HOME=tmp, TACK_WORKSPACE="/nowhere"), capture_output=True, text=True)
    assert gone.returncode == 0 and "nothing to remove" in gone.stdout, gone
    for text in "", "one\n\n", "🦀" * 65536:
        said = files("call", input=json.dumps({"tool": WRITE, "args": json.dumps({"path": "a", "content": text})}))
        assert "wrote a" in said.stdout, said
        assert json.loads(files("call", input=json.dumps({"tool": READ, "args": '{"path":"a"}'})).stdout) == {"Text": {"0": text}}


def together(tmp, far):
    """Changes to one file by programs that start at the same moment, in a home that is not there yet."""
    room, alias = Path(tmp) / "room", Path(tmp) / "alias"
    room.mkdir()
    alias.symlink_to(room)
    for i in range(10):
        homes = [Home(Path(tmp) / f"{i}-{n}") for n in range(2)]
        spec = ["|" + FAR.format(folder=shlex.quote(str(room)))] * 2 if far else [str(room), str(alias)]
        ps = [Popen([TODOS, "add-todo", "--text", "at once"], env=dict(homes[n // 2 % 2 if far else 0].env, TACK_WORKSPACE=spec[n % 2]), stdout=DEVNULL, stderr=PIPE) for n in range(24)]
        for p in ps: assert p.wait(20) == 0, p.stderr.read()
        if not far: assert len(homes[0].log()) == 48
    kept = (room / "TODO.md").read_text().count("at once")
    assert kept == 240, f"{240 - kept} of 240 changes to one file were lost"


def two_plugins(tmp):
    """Two programs in each of two workspaces at once, and a log of every reach."""
    d = Home(tmp)
    rooms = [Path(tmp).resolve() / n for n in ("one", "two")]
    clients = []
    for room in rooms:
        room.mkdir()
        clients += [Client(d, FILES, room).begin(), Client(d, TODOS, room).begin()]

    def work(files, todos, room):
        for i in range(20):
            assert files.tool(WRITE, path="note", content=f"{room} {i}")[0] is None
            assert files.tool(READ, path="note") == (None, f"{room} {i}")
            assert todos.tool("add_todo", text=f"{room.name} {i}") == (None, f"added {room.name} {i}")
    threads = [threading.Thread(target=work, args=(*clients[2 * i:2 * i + 2], room)) for i, room in enumerate(rooms)]
    for t in threads: t.start()
    for t in threads: t.join()
    for room in rooms:
        assert (room / "TODO.md").read_text() == "".join(f"- [ ] {room.name} {n}\n" for n in range(20))
        for plugin, want in ("files", [(WRITE, "write", "note"), (READ, "read", "note")]), ("todos", [("add_todo", "read", "TODO.md"), ("add_todo", "write", "TODO.md")]):
            got = [(l["call"], l["step"], l["about"]) for l in d.log() if l["folder"] == str(room) and l["plugin"] == plugin]
            assert got == want * 20, (room, plugin, len(got))
    assert len(d.log()) == 160
    steps = Counter((l["plugin"], l["step"]) for l in lines(d.home))
    assert all(steps[plugin, step] == n for plugin, n in (("files", 80), ("todos", 40)) for step in ("start", "end")), steps
    for c in clients: c.close()
    print("ok two programs, two workspaces: 160 reaches, all logged")


def world(tmp):
    home = Path(tmp).resolve()
    work = home / "work"
    for d in "work/sub", "out", "empty": (home / d).mkdir(parents=True)
    (home / "out/file").write_text("protected")
    (work / "link").symlink_to(home / "out/file")
    (work / "dirlink").symlink_to(home / "out")
    (work / "dangling").symlink_to(home / "out/new")
    return home, work


def audit(d, at_least):
    lines = d.log()
    assert len(lines) >= at_least and all(l["plugin"] == "files" and l["call"] in (READ, WRITE) for l in lines)
    refused = [l for l in lines if l["code"]]
    assert any(l["about"] == "../out/file" and l["code"] == "fs_denied" for l in refused)
    assert not any(l["call"] == READ and l["step"] == "write" for l in lines)
    return len(lines), len(refused)


def everywhere(place):
    with tempfile.TemporaryDirectory() as tmp:
        home, work = world(tmp)
        d = Home(home)
        s = Client(d, FILES, work) if place == "here" else Client(d, FILES, home / "empty", "|" + FAR.format(folder=shlex.quote(str(work))))
        done = ["handshake", "malformed", "files"]
        try:
            assert run(s.args, env=s.env, cwd=s.cwd, input=b"x" * ((16 << 20) + 1), capture_output=True).returncode != 0, "a line has a limit"
            handshake(s); malformed(s, work); files(s, work)
            n = attempts(s, home, work); done.append(f"{n} attempts refused")
            if "--far" not in sys.argv or place == "here":
                if place == "there": disconnect(s, home); done.append("disconnect")
                seen = swap(s, home, work)
                assert seen.get(None) and "LEAKED" not in seen, seen
                done.append(f"swap {seen}")
            done.append("audit %d reaches, %d refused" % audit(d, n))
            s.close()
        finally:
            s.p.kill()
        print(f"ok {place}: " + "; ".join(done))


def lint(tmp):
    """What .github/scripts/lint.py refuses, and that the code has none of it."""
    script, repo = Path(__file__).resolve().parents[2] / ".github/scripts/lint.py", Path(__file__).resolve().parents[2]
    fn = lambda *body: "fn f(x: u8) -> u8 {\n" + "".join(f"    {line}\n" for line in body) + "}\n"
    program = lambda name: f'const {name}: str = r#"\n' + "text\n" * 21 + '"#\n'
    cases = {
        fn("let y = x", "if y == 0 { return 1 }", "", "y"): "3: no blank line before the guard",
        fn("if x == 0 { return 1 }", "let y = x", "y"): "2: no blank line after the guard",
        fn("for i in [1] {", "    log(i)", "}", "x"): "4: no blank line after the block",
        fn("let y = x", "while y > 0 {", "    y = y - 1", "}", "", "y"): "3: no blank line before the block",
        fn("", "x"): "2: blank line just inside an opening brace",
        fn("x", ""): "3: blank line just before a closing brace",
        "namespace a\n\n\nfn f() {}\n": "3: two blank lines in a row",
        fn(*["let a = 1"] * 70, "x"): "1: function of 73 lines, over 70",
        "// x\n" * 401: "401: 401 lines, over 400",
        program("A") + program("B"): "24: 2 programs in raw strings, over 1",
        'const P: str = r#"\nfunction f(x) {\n  const y = x;\n  if (!y) return;\n  return y;\n}\n"#\n': "4: no blank line before the guard",
    }
    for n, (text, want) in enumerate(cases.items()):
        (Path(tmp) / f"{n}.blood").write_text(text)
        got = run([sys.executable, script, f"{n}.blood"], cwd=tmp, capture_output=True, text=True)
        assert got.returncode == 1 and f"{n}.blood:{want}" in got.stdout, (want, got.stdout)
    (Path(tmp) / "fine.blood").write_text(fn("let y = x", "", "if y == 0 { return 1 }", "", "for i in [1] {", "    log(i)", "}", "", "y"))
    assert run([sys.executable, script, "fine.blood"], cwd=tmp, capture_output=True).returncode == 0
    got = run([sys.executable, script, *(f"{n}.blood" for n in range(len(cases)))], cwd=tmp, capture_output=True, text=True)
    assert "./: 12 .blood files, over 8" in got.stdout or ".: 12 .blood files, over 8" in got.stdout, got.stdout
    got = run([sys.executable, script], cwd=repo, capture_output=True, text=True)
    assert got.returncode == 0, got.stdout[-3000:]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp: lint(tmp)
    print("ok lint: the shapes it refuses, and none in the code")
    with tempfile.TemporaryDirectory() as tmp: two_plugins(tmp)
    with tempfile.TemporaryDirectory() as tmp: unwritable_log(tmp)
    print("ok no log, no answer")
    with tempfile.TemporaryDirectory() as tmp: broken_link(tmp)
    print("ok a broken link stays broken for its call")
    with tempfile.TemporaryDirectory() as tmp: dripping_link(tmp)
    print("ok a far end that never finishes, or never reads, is given up on after a minute; a slow one is not")
    with tempfile.TemporaryDirectory() as tmp: command_line(tmp)
    print("ok command line")
    for far in False, True:
        with tempfile.TemporaryDirectory() as tmp: together(tmp, far)
    print("ok 240 changes to one file, 24 programs at once, all kept: under two names, and from two homes over a link")
    for place in "here", "there": everywhere(place)
