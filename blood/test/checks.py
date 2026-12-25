"""The tools, the log and the break-out attempts, against one daemon and every place a workspace can be.

    python3 test/checks.py <folder from build.sh> [--far '<command with {folder}>']

test/hostile.py has the plugins that attack the daemon itself.
"""
import json, os, shlex, shutil, socket, sys, tempfile, threading, time
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, Popen, run

OUT = Path(sys.argv[1]).resolve()
BIN = str(OUT / "tack")
FAR = sys.argv[sys.argv.index("--far") + 1] if "--far" in sys.argv else "echo $$ > {folder}/../far.pid; exec " + shlex.quote(BIN) + " reach {folder}"
READ, WRITE = "read_text_file", "write_file"


def request(method, params=None, ident="λ"):
    message = {"jsonrpc": "2.0", "method": method}
    if ident is not None: message["id"] = ident
    if params is not None: message["params"] = params
    return json.dumps(message, ensure_ascii=False).encode() + b"\n"


class Daemon:
    """`tack serve` with a home of its own, holding the plugins given."""
    def __init__(self, home, plugins=("files.wasm", "todos.wasm")):
        self.home = Path(home) / "tack"
        self.env = {"TACK_HOME": str(self.home), "PATH": os.environ["PATH"]}
        (self.home / "plugins").mkdir(parents=True, exist_ok=True)
        for plugin in plugins: shutil.copy(OUT / plugin, self.home / "plugins")
        self.start()

    def start(self):
        self.p = Popen([BIN, "serve"], env=self.env, stdout=DEVNULL, stderr=PIPE, text=True)
        self.said = ""
        while "ready at" not in self.said:
            line = self.p.stderr.readline()
            assert line, self.said
            self.said += line

    def log(self):
        file = self.home / "audit.jsonl"
        return [json.loads(l) for l in file.read_text().splitlines()] if file.exists() else []

    def stop(self):
        self.p.kill()
        self.p.wait()
        self.p.stderr.close()


class Client:
    """`tack mcp PLUGIN`, as a harness starts it."""
    def __init__(self, daemon, plugin, cwd, workspace=None):
        self.env = dict(daemon.env, **({"TACK_WORKSPACE": workspace} if workspace else {}))
        self.args, self.cwd = [BIN, "mcp", plugin], cwd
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

    def tool(self, name, **args):
        got = self.ask("tools/call", {"name": name, "arguments": args})["result"]
        text = got["content"][0]["text"]
        return (got["_meta"]["error"]["code"], text) if got.get("isError") else (None, json.loads(text))

    def close(self):
        self.p.stdin.close()
        assert self.p.wait(3) == 0
        self.p.stdout.close()


def handshake(s):
    assert s.ask("tools/list")["error"]["code"] == -32002
    init = request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}})
    s.send(init[:14])
    assert not select([s.p.stdout], [], [], 0.03)[0], "half a line gets no answer"
    s.send(init[14:])
    assert s.reply()["result"]["serverInfo"]["name"] == "filesystem"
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
    s.send(plain.replace(b'"name":', b'"name":"read_text_file","name":'))
    assert s.reply()["error"]["code"] == -32602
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


def unwritable_log(tmp):
    d = Daemon(tmp)
    try:
        (d.home / "audit.jsonl").mkdir()
        (Path(tmp) / "secret").write_text("deep")
        got = run([BIN, "call", "filesystem", "read-text-file", "--path", "secret"], env=d.env, cwd=tmp, capture_output=True)
        assert got.returncode == 1 and b"audit_failed" in got.stderr and b"deep" not in got.stdout, got
    finally:
        d.stop()


def together(d, room):
    """Changes to one file sent at the same moment, over connections that are already open."""
    order = {"Call": {"plugin": "todos", "workspace": str(room), "tool": "add_todo", "args": '{"text":"at once"}'}}
    for _ in range(20):
        lines = [socket.socket(socket.AF_UNIX) for _ in range(12)]
        for l in lines: l.connect(str(d.home / "tack.sock"))
        for l in lines: l.sendall(json.dumps(order).encode() + b"\n")
        for l in lines:
            assert b"added" in l.recv(4096)
            l.close()
    kept = (room / "TODO.md").read_text().count("at once")
    assert kept == 240, f"{240 - kept} of 240 changes to one file were lost"


def two_plugins(tmp):
    """The gate for stage 1: one daemon, two plugins, two workspaces at once, and a log of every reach."""
    d = Daemon(tmp)
    try:
        rooms = [Path(tmp).resolve() / n for n in ("one", "two")]
        clients = []
        for room in rooms:
            room.mkdir()
            clients += [Client(d, "filesystem", room), Client(d, "todos", room)]
        for c in clients: c.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}}); c.send(request("notifications/initialized", ident=None))

        def work(files, todos, room):
            for i in range(20):
                assert files.tool(WRITE, path="note", content=f"{room} {i}")[0] is None
                assert files.tool(READ, path="note") == (None, f"{room} {i}")
                assert todos.tool("add_todo", text=f"{room.name} {i}") == (None, f"added {room.name} {i}")
        threads = [threading.Thread(target=work, args=(*clients[2 * i:2 * i + 2], room)) for i, room in enumerate(rooms)]
        for t in threads: t.start()
        for t in threads: t.join()
        for i, room in enumerate(rooms):
            assert (room / "TODO.md").read_text() == "".join(f"- [ ] {room.name} {n}\n" for n in range(20))
            for plugin, want in ("filesystem", [(WRITE, "write", "note"), (READ, "read", "note")]), ("todos", [("add_todo", "read", "TODO.md"), ("add_todo", "write", "TODO.md")]):
                got = [(l["tool"], l["op"], l["path"]) for l in d.log() if l["workspace"] == str(room) and l["plugin"] == plugin]
                assert got == want * 20, (room, plugin, len(got))
        assert len(d.log()) == 160
        together(d, rooms[0])
        again = run([BIN, "serve"], env=d.env, capture_output=True, text=True)
        assert again.returncode == 1 and "already_running" in again.stderr, again
        d.stop()
        assert clients[0].tool(READ, path="note")[0] == "no_daemon"
        d.start()
        got = clients[0].tool(READ, path="note")
        assert got == (None, f"{rooms[0]} 19"), f"a client outlives a daemon that was killed: {got}"
        for c in clients: c.close()
    finally:
        d.stop()
    print("ok two plugins, two workspaces: 160 reaches, all logged; 240 changes to one file, 12 at once, all kept; the daemon came back after a kill")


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
    assert len(lines) >= at_least and all(l["plugin"] == "filesystem" and l["tool"] in (READ, WRITE) for l in lines)
    refused = [l for l in lines if l["refused"]]
    assert any(l["path"] == "../out/file" and l["refused"] == "fs_denied" for l in refused)
    assert not any(l["tool"] == READ and l["op"] == "write" for l in lines)
    return len(lines), len(refused)


def everywhere(place):
    with tempfile.TemporaryDirectory() as tmp:
        home, work = world(tmp)
        d = Daemon(home)
        s = Client(d, "filesystem", work) if place == "here" else Client(d, "filesystem", home / "empty", "|" + FAR.format(folder=shlex.quote(str(work))))
        done = ["handshake", "malformed", "files"]
        try:
            assert run(s.args, env=s.env, cwd=s.cwd, input=b"x" * (16 << 20), capture_output=True).returncode != 0, "a line has a limit"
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
            d.stop()
        print(f"ok {place}: " + "; ".join(done))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp: two_plugins(tmp)
    with tempfile.TemporaryDirectory() as tmp: unwritable_log(tmp)
    print("ok no log, no answer")
    for place in "here", "there": everywhere(place)
