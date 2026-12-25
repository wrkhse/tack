"""The file tools over the CLI and MCP: `python3 files/tools.py <files binary>`."""
import json, os, sys, tempfile
from pathlib import Path
from select import select
from subprocess import PIPE, Popen, run
from time import monotonic

BIN = str(Path(sys.argv[1]).resolve())
READ, WRITE = "read_text_file", "write_file"


def request(method, params=None, ident="λ"):
    message = {"jsonrpc": "2.0", "method": method}
    if ident is not None: message["id"] = ident
    if params is not None: message["params"] = params
    return json.dumps(message, ensure_ascii=False).encode() + b"\n"


def cli(home, *args, data=b""):
    return run([BIN, *map(str, args)], env={"HOME": str(home)}, cwd=home, input=data, capture_output=True, timeout=30)


class Server:
    def __init__(self, home):
        self.p = Popen([BIN, "--mcp"], env={"HOME": str(home)}, cwd=home, stdin=PIPE, stdout=PIPE)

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

    def call(self, name, path, want, error=None, **args):
        got = self.ask("tools/call", {"name": name, "arguments": {"path": str(path), **args}})["result"]
        text = got["content"][0]["text"]
        if error:
            assert got["isError"] and got["_meta"]["error"]["code"] == error, got
        else:
            assert not got.get("isError"), got
            text = json.loads(text)
        assert want is None or text == want, text[:200]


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
    path = work / "never"
    s.send(b"{oops\n")
    assert s.reply(None)["error"]["code"] == -32700
    assert s.ask("unknown")["error"]["code"] == -32601
    for bad in {}, {"content": 123}, {"content": "bad", "extra": 42}:
        s.call(WRITE, path, None, "invalid_args", **bad)
    plain = request("tools/call", {"name": WRITE, "arguments": {"path": str(path), "content": "bad"}})
    s.send(plain.replace(b'"path":', b'"path":"unused","pa\\u0074h":'))
    assert s.reply()["result"]["isError"], "a repeated key, even when escaped"
    s.send(plain.replace(b'"name":', b'"name":"read_text_file","name":'))
    assert s.reply()["error"]["code"] == -32602
    s.send(request("tools/call", {"name": WRITE, "arguments": {"path": str(path), "content": "bad"}}, None))
    assert s.ask("ping")["result"] == {} and not path.exists(), "a notification runs nothing"


def files(s, home, work, ref):
    note = work / 'a "note" λ.md'
    for text in "α\r\nbeta\nend\n", "", "🦀" * 65536, "one\ntwo\n":
        s.call(WRITE, note, f"wrote {note}", content=text)
        assert note.read_bytes() == text.encode()
        s.call(READ, note, text)
    s.call(READ, note, "one", head=1)
    s.call(READ, note, "two", tail=1)
    s.call(READ, note, None, "invalid_args", head=1, tail=1)
    assert cli(home, "read-text-file", "--path", note).stdout.rstrip() == b"one\ntwo"
    assert cli(home, "read-text-file", "--path", note, "--tail", "-1").returncode != 0
    s.call(READ, ref / "file", "protected")
    for path in [ref / "file", home / "other", f"{work}/../other", work / "link"]:
        s.call(WRITE, path, f"fs_denied {path}", "fs_denied", content="no")
    for path in [home / "other", f"{work}/../other", work / "link"]:
        s.call(READ, path, f"fs_denied {path}", "fs_denied")
    assert (home / "other").read_text() == (ref / "file").read_text() == "protected"
    (work / "malformed").write_bytes(b"\xff")
    (work / "oversize").write_bytes(b"x" * 8388609)
    for name in "missing", "malformed", "oversize":
        s.call(READ, work / name, None, "fs_failed")


def deadline(s, work):
    os.mkfifo(work / "blocked")
    start = monotonic()
    s.call(READ, work / "blocked", None, "deadline_passed")
    assert 9 < monotonic() - start < 14
    assert s.ask("ping")["result"] == {}, "still serving"


with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp).resolve()
    work, ref = home / "work", home / "reference"
    work.mkdir()
    ref.mkdir()
    (ref / "file").write_text("protected")
    (home / "other").write_text("protected")
    (work / "link").symlink_to(home / "other")
    assert json.loads(cli(home, "--list").stdout) == {"tools": []}
    assert cli(home, "grant", "--write", work, "--read", ref).returncode == 0
    assert cli(home, "--mcp", data=b"x" * (16 << 20)).returncode != 0, "a line has a limit"
    server = Server(home)
    try:
        for check, args in [(handshake, ()), (malformed, (work,)), (files, (home, work, ref)), (deadline, (work,))]:
            check(server, *args)
            print("ok", check.__name__)
        server.p.stdin.close()
        assert server.p.wait(3) == 0
    finally:
        server.p.kill()
