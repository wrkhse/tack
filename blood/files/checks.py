"""The file tools and the break-out attempts, against every place a workspace can be.

    python3 checks.py <files binary> [--wasm <files.wasm> <host.mjs>] [--far '<command with {folder}>']

Ported from files/tools.py (handshake, malformed, files) and confine/hostile.py (the attempts a
plugin's caller can express). Paths are relative to the workspace: that is the one deliberate change.
"""
import json, os, shlex, subprocess, sys, tempfile, threading, time
from pathlib import Path
from select import select
from subprocess import PIPE, Popen, run

BIN = str(Path(sys.argv[1]).resolve())
WASM = [str(Path(p).resolve()) for p in sys.argv[sys.argv.index("--wasm") + 1:][:2]] if "--wasm" in sys.argv else None
FAR = sys.argv[sys.argv.index("--far") + 1] if "--far" in sys.argv else "echo $$ > {folder}/../far.pid; exec " + shlex.quote(BIN) + " --reach {folder}"
READ, WRITE = "read_text_file", "write_file"


def request(method, params=None, ident="λ"):
    message = {"jsonrpc": "2.0", "method": method}
    if ident is not None: message["id"] = ident
    if params is not None: message["params"] = params
    return json.dumps(message, ensure_ascii=False).encode() + b"\n"


class Native:
    """The plugin as its own program, speaking MCP."""
    def __init__(self, home, cwd, workspace=None):
        self.env = {"HOME": str(home), "TACK_AUDIT": str(home / "audit.jsonl"), "PATH": os.environ["PATH"]}
        if workspace: self.env["TACK_WORKSPACE"] = workspace
        self.cwd = cwd
        self.p = Popen([BIN, "--mcp"], env=self.env, cwd=cwd, stdin=PIPE, stdout=PIPE)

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


class Wasm:
    """The plugin as a WebAssembly module inside a host that gives it two imports."""
    def __init__(self, home, cwd):
        self.p = Popen(["node", WASM[1], WASM[0], str(cwd)], env={"PATH": os.environ["PATH"]}, cwd=home, stdin=PIPE, stdout=PIPE)

    def tool(self, name, **args):
        self.p.stdin.write(json.dumps({name: args}).encode() + b"\n")
        self.p.stdin.flush()
        assert select([self.p.stdout], [], [], 14)[0], "no reply"
        got = json.loads(self.p.stdout.readline())
        return (None, got["ok"]) if "ok" in got else (got["refused"]["code"], got["refused"]["message"])

    def close(self):
        self.p.stdin.close()
        assert self.p.wait(3) == 0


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
        assert s.tool(READ, path=name)[0] == "fs_failed", name
    assert time.monotonic() - start < 2, "a pipe in the workspace does not hang the call"


def attempts(s, home, work):
    """What hostile.py tries with system calls, tried here the only way a caller can: through arguments."""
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


def unwritable_audit(home, work):
    env = {"HOME": str(home), "TACK_AUDIT": str(home / "no/such/folder/audit.jsonl")}
    got = run([BIN, "read-text-file", "--path", "sub/deep.txt"], env=env, cwd=work, capture_output=True)
    assert got.returncode != 0 and b"audit_failed" in got.stderr and b"deep" not in got.stdout, got


def world(tmp):
    home = Path(tmp).resolve()
    work = home / "work"
    for d in "work/sub", "out", "empty": (home / d).mkdir(parents=True)
    (home / "out/file").write_text("protected")
    (work / "link").symlink_to(home / "out/file")
    (work / "dirlink").symlink_to(home / "out")
    (work / "dangling").symlink_to(home / "out/new")
    return home, work


def audit(home, at_least):
    lines = [json.loads(l) for l in (home / "audit.jsonl").read_text().splitlines()]
    assert len(lines) >= at_least and all(l["plugin"] == "filesystem" and l["tool"] in (READ, WRITE) for l in lines)
    refused = [l for l in lines if l["refused"]]
    assert any(l["path"] == "../out/file" and l["refused"] == "fs_denied" for l in refused)
    assert not any(l["tool"] == READ and l["op"] == "write" for l in lines)
    return len(lines), len(refused)


for place in ["here", "there"] + (["wasm"] if WASM else []):
    with tempfile.TemporaryDirectory() as tmp:
        home, work = world(tmp)
        if place == "here": s = Native(home, work)
        elif place == "there": s = Native(home, home / "empty", "|" + FAR.format(folder=shlex.quote(str(work))))
        else: s = Wasm(home, work)
        done = []
        try:
            if place != "wasm":
                assert run([BIN, "--mcp"], env=s.env, cwd=s.cwd, input=b"x" * (16 << 20), capture_output=True).returncode != 0, "a line has a limit"
                handshake(s); malformed(s, work); done += ["handshake", "malformed"]
            files(s, work); done.append("files")
            if place == "here": unwritable_audit(home, work); done.append("no audit, no answer")
            n = attempts(s, home, work); done.append(f"{n} attempts refused")
            if place == "there" and "--far" not in sys.argv: disconnect(s, home); done.append("disconnect")
            if "--far" not in sys.argv or place == "here":
                seen = swap(s, home, work)
                # The stand-in Wasm host checks a path and then opens it, so it is expected to lose this race.
                assert place == "wasm" or (seen.get(None) and "LEAKED" not in seen), seen
                done.append(f"swap {seen}")
            if place != "wasm": done.append("audit %d reaches, %d refused" % audit(home, n))
            s.close()
        finally:
            s.p.kill()
        print(f"ok {place}: " + "; ".join(done))
