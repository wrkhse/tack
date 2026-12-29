"""A plugin on another machine: who gets in, and what becomes of events when the connection or the server breaks.

    python3 lib/tests/server.py <folder from build.sh>

Both machines are scratch folders here, with a connection between them that can be cut. Needs node on PATH.
"""
import json, re, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request
from pathlib import Path

sys.argv = [*sys.argv[:2], "none"]
from deliver import Home

CODEX = """#!/bin/sh
case "$1 $2" in
    "queue --thread=lost") echo "no rollout found" >&2; exit 1;;
    queue*) test -f "$HOME/off" && exit 1; echo "$2 $3" >> "$HOME/queued";;
esac
"""
OPENCODE = """
import plugin from "./index.mjs";
const nothing = async () => {};
await plugin.setup({
  location: { directory: process.cwd(), project: { id: "p" } },
  tool: { transform: nothing },
  session: {
    get: async () => ({ projectID: "p", location: { directory: process.cwd() } }),
    synthetic: async ({ text }) => console.log(text),
  },
});
"""


class Link:
    """A road to the server. `cut` ends what is on it and lets nobody in, `hush` only swallows everything."""
    def __init__(self, to):
        self.to, self.open, self.hush, self.live = to, True, False, []
        self.door = socket.create_server(("127.0.0.1", 0))
        self.port = self.door.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            here, _ = self.door.accept()
            try: there = socket.create_connection(("127.0.0.1", self.to)) if self.open else None
            except OSError: there = None
            if not there: here.close(); continue
            self.live += [here, there]
            for a, b in (here, there), (there, here): threading.Thread(target=self.pump, args=(a, b), daemon=True).start()

    def pump(self, a, b):
        try:
            while said := a.recv(65536):
                if not self.hush: b.sendall(said)
        except OSError: pass
        for s in a, b:
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass

    def cut(self):
        self.open = False
        for s in self.live:
            try: s.shutdown(socket.SHUT_RDWR)
            except OSError: pass
        self.live = []


def ask(url, token, body=None):
    head = {"authorization": f"Bearer {token}"} if token else {}
    try:
        with urllib.request.urlopen(urllib.request.Request(url, body and json.dumps(body).encode(), head), timeout=10) as r: return r.status, json.loads(r.read())
    except urllib.error.HTTPError as e: return e.code, e.read().decode()


def until(done, seconds, what):
    end = time.time() + seconds
    while not done():
        assert time.time() < end, what
        time.sleep(0.05)


with tempfile.TemporaryDirectory(dir="/tmp") as tmp, Home(Path(tmp) / "there") as there, Home(Path(tmp) / "here") as here:
    with socket.create_server(("127.0.0.1", 0)) as free: port = free.getsockname()[1]
    said = there("install", "server", "--listen", f"127.0.0.1:{port}")
    token, line = re.search(r"token is (\w+)", said)[1], re.search(r"^\* \* \* \* \* (.*)$", said, re.M)[1]
    def up():
        try: return ask(f"http://127.0.0.1:{port}/events", None)[0] == 401
        except OSError: return False
    until(up, 10, "nobody listens")

    url = f"http://127.0.0.1:{port}/sourcefed"
    order = {"jsonrpc": "2.0", "id": 7, "method": "describe", "params": {}}
    assert [ask(url, t, order)[0] for t in (None, "x", token + "x", token[:-1])] == [401] * 4
    assert ask(url.replace("sourcefed", "chauffeur"), token, order)[0] == 404
    code, got = ask(url, token, order)
    assert (code, got["id"]) == (200, 7) and "watch" in got["result"], got
    assert "no_method" in ask(url, token, order | {"method": "install"})[1]["error"]["message"]
    print("ok only who has the token gets in, and only to what a plugin on a server may be asked")

    link = Link(port)
    stub = here.dir / "stub/codex"
    stub.parent.mkdir(); stub.write_text(CODEX); stub.chmod(0o755)
    here.env |= {"TACK_TOKEN": token, "PATH": f"{stub.parent}:{here.env['PATH']}", "CODEX_HOME": str(here.dir / "codex")}
    for agent in "opencode", "codex": here("install", agent, "--server", f"http://127.0.0.1:{link.port}")
    here.watch("w")
    for name, thread in ("c", "open"), ("lost", "lost"):
        here("call", input=json.dumps({"tool": "watch", "args": json.dumps({"name": name}), "by": {"harness": "codex", "session": thread, "id": "c"}}))
    assert "w (lines)" in there("watching") and not (here.dir / "home/daemon.db").exists(), "it also runs here"

    shutil.copy(here.dir / "config/opencode/plugins/sourcefed/index.js", here.dir / "index.mjs")
    (here.dir / "try.mjs").write_text(OPENCODE)
    heard = (here.dir / "heard").open("w+")
    agents = [subprocess.Popen(["node", here.dir / "try.mjs"], env=here.env, cwd=here.dir / "work", stdout=heard, stderr=subprocess.DEVNULL)]
    agents += [subprocess.Popen([here.dir / "home/bin/sourcefed", "mcp", "codex"], env=here.env, cwd=here.dir / "work", stdin=subprocess.PIPE, stdout=subprocess.DEVNULL) for _ in range(2)]

    def times(text):
        queued = here.dir / "queued"
        return (here.dir / "heard").read_text().count(f"w: {text}\n"), queued.read_text().count(f"c: {text}\n") if queued.exists() else 0
    sent = []
    def send(text):
        sent.append(text)
        for name in "w", "c": there("send", name, f"{len(sent)}:{text}")
    def arrives(text, seconds):
        began = time.time()
        until(lambda: min(times(text)) > 0, seconds, (text, times(text), there("events")))
        return time.time() - began
    try:
        send("before"); arrives("before", 20)
        send("now"); took = arrives("now", 5)
        print(f"ok an event there reaches OpenCode and Codex here after {took * 1000:.0f} ms")
        link.cut()
        refused = subprocess.run([here.dir / "home/bin/sourcefed", "watching"], env=here.env, capture_output=True, text=True)
        assert refused.returncode and "does not answer" in refused.stderr, refused
        send("cut"); time.sleep(3)
        assert times("cut") == (0, 0)
        link.open = True; arrives("cut", 20)
        link.hush = True; send("silent"); time.sleep(20); link.hush = False; arrives("silent", 40)
        there.kill(); time.sleep(1)
        # As cron does it: with a shell, and nothing of the person's.
        subprocess.run(["/bin/sh", "-c", line], env={k: there.env[k] for k in ("HOME", "TACK_HOME")} | {"PATH": "/usr/bin:/bin"}, check=True)
        send("killed"); arrives("killed", 20)
        print("ok events wait while the connection is cut or silent, or the server is killed, and the line for cron starts it again")

        (here.dir / "off").touch(); send("later"); time.sleep(3)
        (here.dir / "off").unlink(); arrives("later", 80)
        there("send", "lost", "1:new"); there("send", "lost", "2:old")
        there.fate(r"old \[waiting\]$")
        base = sqlite3.connect(there.dir / "home/daemon.db", timeout=20)
        base.execute("update events set at = at - 8 * 86400000 where id = (select max(id) from events)"); base.commit(); base.close()
        until(lambda: re.search(r"old \[dropped: its session is gone\]", there("events")), 80, there("events"))
        assert re.search(r"new \[waiting\]", there("events")), there("events")
        assert all(times(text) == (1, 1) for text in sent), [(t, times(t)) for t in sent]
        print("ok each came once; Codex gets what it could not take before, and a session gone for a week loses its events")
    finally:
        for p in agents[1:]: p.stdin.close()
        time.sleep(1); agents[0].kill()
        for p in agents: p.wait()
    until(lambda: not here.pids(), 5, "something still runs here")
    here("install", "opencode")
    assert "nothing" in here("watching").lower() or "w (lines)" not in here("watching"), "it still asks the server"
    print("ok nothing is left running, and installing it without a server brings it back here")
