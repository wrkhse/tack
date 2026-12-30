"""A plugin on another machine: who gets in, and what becomes of events when the connection or the server breaks.

    python3 lib/tests/server.py <folder from build.sh>

Both machines are scratch folders here, with a connection between them that can be cut. Needs node on PATH.
"""
import json, re, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.argv = [*sys.argv[:2], "none"]
from deliver import Home

CODEX = """#!/bin/sh
case "$1 $2" in
    "queue --thread=lost") echo "no rollout found" >&2; exit 1;;
    queue*) if test -f "$HOME/off"; then case "$3" in *"$(cat "$HOME/off")"*) exit 1;; esac; fi; echo "$2 $3" >> "$HOME/queued"; if test -f "$HOME/slow"; then sleep 2; fi;;
esac
"""
OPENCODE = """
import { existsSync } from "node:fs";
import plugin from "./index.mjs";
const tools = {}, had = new Set();
await plugin.setup({
  location: { directory: process.cwd(), project: { id: "p" } },
  tool: {
    transform: async (change) => change({ namespace() {}, add: (tool) => (tools[tool.name] = tool) }),
  },
  session: {
    get: async () => ({ projectID: "p", location: { directory: process.cwd() } }),
    synthetic: async ({ id, text }) => {
      // As OpenCode does with an id it already has.
      if (!had.has(id)) console.log(text);
      had.add(id);
      while (existsSync("hold")) await new Promise((done) => setTimeout(done, 50));
    },
  },
});
const { execute } = tools.watch;
if (process.argv[2]) console.log(await execute({ name: process.argv[2] }, { sessionID: "ses_one", id: "c" }));
"""
PI = """
import { existsSync } from "node:fs";
import plugin from "./pi.mjs";
const entries = [], hears = [], tools = {};
await plugin({
  on: (name, act) => name === "session_start" && hears.push(act),
  getAllTools: () => [],
  registerTool: (tool) => (tools[tool.name] = tool),
  registerCommand() {},
  sendMessage: (message) => {
    console.log(message.content);
    entries.push(message);
  },
});
const ctx = { cwd: process.cwd(), hasUI: true, sessionManager: { getSessionId: () => "one", getEntries: () => entries } };
for (const act of hears) await act({}, ctx);
console.log("tools");
while (!existsSync("back")) await new Promise((done) => setTimeout(done, 50));
await tools.sourcefed_watch.execute("c", { name: "p" }, undefined, undefined, ctx);
console.log("watching");
"""


class Link:
    """A road to the server. `cut` ends what is on it and lets nobody in, `hush` only swallows everything."""
    def __init__(self, to):
        self.to, self.open, self.hush, self.live, self.said = to, True, False, [], []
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
                self.said.append(said)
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


def refuses(home, *args, program="sourcefed", input="", **env):
    p = subprocess.run([home.dir / program, *args], env=home.env | env, cwd=home.dir / "work", input=input, capture_output=True, text=True, timeout=60)
    assert p.returncode, (args, p.stdout)
    return p.stderr


def until(done, seconds, what):
    end = time.time() + seconds
    while not done():
        assert time.time() < end, what
        time.sleep(0.05)


def folders(home):
    with sqlite3.connect(home.dir / "home/daemon.db", timeout=20) as base: return [json.loads(w)["folder"] for w, in base.execute("select work from works")]


with tempfile.TemporaryDirectory(dir="/tmp") as tmp, Home(Path(tmp) / "there's 1%") as there, Home(Path(tmp) / "here") as here:
    for h in there, here: shutil.copy(Path(sys.argv[1]) / "files", h.dir / "files")
    with socket.create_server(("127.0.0.1", 0)) as taken:
        port = taken.getsockname()[1]
        busy = refuses(there, "install", "server", "--listen", f"127.0.0.1:{port}")
        assert "nothing answers" in busy and not (there.dir / "home/server.json").exists(), busy
    assert "background" in refuses(there, "install", "server", program="files") and not (there.dir / "home/server.json").exists()
    said = there("install", "server", "--listen", f"127.0.0.1:{port}")
    token, line = re.search(r"token is (\w+)", said)[1], re.search(r"^\* \* \* \* \* (.*)$", said, re.M)[1]
    assert "there'\\''s 1\\%/" in line, line
    def up():
        try: return ask(f"http://127.0.0.1:{port}/events", None)[0] == 401
        except OSError: return False
    until(up, 10, "nobody listens")
    # Another address that is taken changes nothing, and what was removed meanwhile stays removed.
    settings = there.dir / "home/server.json"; before = json.loads(settings.read_text())
    with socket.create_server(("127.0.0.1", 0)) as taken:
        other = "install", "server", "--listen", f"127.0.0.1:{taken.getsockname()[1]}"
        refuses(there, *other)
        assert json.loads(settings.read_text()) == before; until(up, 10, "nobody listens any more")
        with ThreadPoolExecutor(1) as pool:
            late = pool.submit(refuses, there, *other)
            until(lambda: json.loads(settings.read_text()) != before, 5, "it does not try"); there("install", "server", "--remove"); late.result()
            assert not settings.exists()
            settings.write_text(json.dumps(before)); late = pool.submit(refuses, there, *other)
            until(lambda: json.loads(settings.read_text()) != before, 5, "it does not try")
            mine = before | {"token": "mine"}; settings.write_text(json.dumps(mine)); late.result()
            assert json.loads(settings.read_text()) == mine
    there.kill()
    for bad in "{", '{"token": "x", "plugin": ["sourcefed"]}':
        settings.write_text(bad)
        for how in ["--remove"], []: assert "cannot be read" in refuses(there, "install", "server", *how) and settings.read_text() == bad
    assert not there.pids("daemon"), "it starts what cannot work"
    settings.unlink()
    slow = there.dir / "home/bin/slow"; slow.write_text("#!/bin/sh\ntouch called\nexec sleep 10\n"); slow.chmod(0o755)
    # The one before can hold the address for a moment.
    with socket.create_server(("127.0.0.1", port)):
        settings.write_text(json.dumps(before | {"plugins": ["sourcefed", "slow"]}))
        # One whose daemon is gone does not wait for it.
        subprocess.run([there.dir / "home/bin/sourcefed", "door"], env=there.env, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=1.5)
        there("watching")
        until(lambda: there.pids("door"), 5, "it does not start"); time.sleep(0.5)
    until(up, 2, "it gave up on the address")

    url = f"http://127.0.0.1:{port}/sourcefed"
    order = {"jsonrpc": "2.0", "id": 7, "method": "describe", "params": {}}
    assert [ask(url, t, order)[0] for t in (None, "x", token + "x", token[:-1])] == [401] * 4
    assert ask(url.replace("sourcefed", "chauffeur"), token, order)[0] == 404
    code, got = ask(url, token, order)
    assert (code, got["id"]) == (200, 7) and got["jsonrpc"] == "2.0" and "watch" in got["result"], got
    assert "no_method" in ask(url, token, order | {"method": "install"})[1]["error"]["message"]
    ask(url, token, order | {"method": "call", "params": {"input": '{"tool": "watch", "args": "{\\"name\\": \\"nowhere\\"}"}'}})
    assert folders(there) == [str(there.dir / "home/work")], "a plugin works where the tokens are"
    there("unwatch", "nowhere")
    assert "other machines use" in refuses(there, "install", "opencode", "--server", f"http://127.0.0.1:{port}", TACK_TOKEN=token)
    print("ok only who has the token gets in, and only to what a plugin on a server may be asked")

    link = Link(port)
    stub = here.dir / "stub/codex"
    stub.parent.mkdir(); stub.write_text(CODEX); stub.chmod(0o755)
    here.env |= {"TACK_TOKEN": token, "PATH": f"{stub.parent}:{here.env['PATH']}", "CODEX_HOME": str(here.dir / "codex")}
    far = "--server", f"http://127.0.0.1:{link.port}"
    here.watch("old")
    assert "old" in refuses(here, "install", "opencode", *far), "a watch here would go on unseen"
    # One that waits here is still here when the plugin comes back.
    here("send", "old", "1:left"); here.fate(r"left \[waiting\]$")
    here("unwatch", "old"); here.kill()
    aside = here.dir / "aside"; aside.mkdir()
    for f in (here.dir / "home").glob("daemon.db*"): f.rename(aside / f.name)
    # This session is open from before the move.
    here("install", "opencode")
    shutil.copy(here.dir / "config/opencode/plugins/sourcefed/index.js", here.dir / "index.mjs")
    (here.dir / "try.mjs").write_text(OPENCODE)
    heard = (here.dir / "heard").open("w+")
    agents = [subprocess.Popen(["node", here.dir / "try.mjs"], env=here.env, cwd=here.dir / "work", stdout=heard, stderr=subprocess.DEVNULL)]
    time.sleep(2)
    assert "background" in refuses(here, "install", "opencode", *far, program="files")
    assert "token" in refuses(here, "install", "opencode", *far, TACK_TOKEN="wrong")
    with socket.create_server(("127.0.0.1", 0)) as web:
        def answer(said, first=lambda: None):
            with web.accept()[0] as c: c.recv(65536); first(); c.sendall(f"HTTP/1.1 200 OK\r\nContent-Length: {len(said)}\r\nConnection: close\r\n\r\n{said}".encode())
        other = "install", "opencode", "--server", f"http://127.0.0.1:{web.getsockname()[1]}"
        with ThreadPoolExecutor(1) as pool:
            for said in "{}", '{"result":"ok"}':
                pool.submit(answer, said); assert "does not answer" in refuses(here, *other), "it takes any web server"
            pool.submit(answer, '{"result":"[]"}', lambda: here.watch("late")); assert "late" in refuses(here, *other), "a watch from meanwhile would go on unseen"
        here("unwatch", "late")
    foreign = here.dir / "config/opencode/plugins/sourcefed/index.js"; own = foreign.read_text()
    foreign.write_text("theirs"); refuses(here, "install", "opencode", *far); foreign.write_text(own)
    here.env["PI_CODING_AGENT_DIR"] = str(here.dir / "pi"); (here.dir / "pi").touch()
    refuses(here, "install", "pi", *far); (here.dir / "pi").unlink()
    assert not list((here.dir / "home").glob("servers/*.json")), "it moved, though it was not installed"
    here.kill()
    for f in (here.dir / "home").glob("daemon.*"): f.unlink()
    # As a person does, who is asked for the token.
    del here.env["TACK_TOKEN"]
    here("install", "opencode", *far, "--folder", str(there.dir / "work"), input=token + "\n")
    for agent in "codex", "pi": here("install", agent, "--server", far[1] + "/", "--folder", str(there.dir / "work"), input=token + "\n")
    assert "itself on a server" in refuses(here, "install", "server")
    assert "nothing" in refuses(here, "unwatch", "nothing"), "it does not say why"
    assert "no_harness" in refuses(here, "install", "opencod")
    here.watch("w"); link.said.clear(); here("watching")
    asked = b"".join(link.said)
    assert b'"jsonrpc":"2.0"' in asked and asked.count(b'"method":"call"') == 1 and b'"describe"' not in asked, asked
    for name, thread in ("c", "open"), ("lost", "lost"):
        here("call", input=json.dumps({"tool": "watch", "args": json.dumps({"name": name}), "by": {"harness": "codex", "session": thread, "id": "c"}}))
    assert json.loads(there("call", input=json.dumps({"tool": "watching", "args": "{}"}))) and str(there.dir / "work") in folders(there)
    assert "w (lines)" in there("watching") and not (here.dir / "home/daemon.db").exists(), "it also runs here"

    # As Codex starts it.
    server = json.loads((here.dir / "home/codex/sourcefed/.codex-plugin/plugin.json").read_text())["mcpServers"]["sourcefed"]
    agents += [subprocess.Popen([server["command"], *server["args"]], env=here.env, cwd=here.dir / "work", stdin=subprocess.PIPE, stdout=(here.dir / "codex.txt").open("a")) for _ in range(2)]

    # An agent that is started while the server is away has its tools once it is back.
    link.cut()
    shutil.copy(here.dir / "pi/extensions/sourcefed/index.js", here.dir / "pi.mjs"); (here.dir / "trypi.mjs").write_text(PI)
    # Pi brings this one, and only its screens use it.
    tui = here.dir / "node_modules/@earendil-works/pi-tui"; tui.mkdir(parents=True)
    (tui / "package.json").write_text('{"type": "module", "exports": "./index.js"}')
    (tui / "index.js").write_text("export const Editor = 0, matchesKey = 0, truncateToWidth = 0, visibleWidth = 0;")
    pi = (here.dir / "pi.txt").open("w+")
    agents += [subprocess.Popen(["node", here.dir / "trypi.mjs"], env=here.env, cwd=here.dir / "work", stdin=subprocess.PIPE, stdout=pi, stderr=subprocess.DEVNULL)]
    def shown(text): return (here.dir / "pi.txt").read_text().count(f"{text}\n")
    until(lambda: shown("tools"), 10, "Pi does not start"); link.open = True; (here.dir / "work/back").touch()
    until(lambda: shown("watching"), 10, "Pi has no tools")
    there("send", "p", "1:for Pi"); until(lambda: shown("p: for Pi"), 20, "Pi hears nothing"); there.fate(r"for Pi \[sent\]$")
    assert shown("p: for Pi") == 1
    with subprocess.Popen(["node", here.dir / "try.mjs", "o"], env=here.env, cwd=here.dir / "work", stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True) as p:
        said = p.stdout.readline(); p.kill()
    assert "watching o" in said, said
    for says in {"method": "initialize", "id": 1, "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}, {"method": "notifications/initialized"}, {"method": "tools/call", "id": 2, "params": {"name": "watching", "arguments": {}}}:
        agents[1].stdin.write(json.dumps({"jsonrpc": "2.0"} | says).encode() + b"\n")
    agents[1].stdin.flush()
    until(lambda: "w (lines)" in (here.dir / "codex.txt").read_text(), 10, "Codex does not ask the server")
    for name in "p", "o": assert f"{name} (lines)" in there("watching"), name
    print("ok the tools of OpenCode, Codex and Pi work there, also in an agent that was started while the server was away")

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
        here("logs"); here("--help")
        send("cut"); time.sleep(3)
        assert times("cut") == (0, 0)
        link.open = True; arrives("cut", 20)
        link.hush = True; send("silent"); time.sleep(20); link.hush = False
        # A call that was swallowed holds them up for 80 s.
        arrives("silent", 100)
        # Only the daemon, so that what listens has to notice.
        old = there.pids("door"); assert len(old) == 1, old
        def hangs():
            try: ask(url.replace("sourcefed", "slow"), token, order)
            except OSError: pass
        call = threading.Thread(target=hangs); call.start(); until((there.dir / "home/work/called").exists, 5, "it is not called")
        assert there.pids("door") == old
        there.kill("daemon"); until(lambda: old[0] not in there.pids("door"), 3, "it listens without its daemon"); call.join()
        there.kill(); time.sleep(1)
        # As cron does it: with a shell, and nothing of the person's.
        subprocess.run(["/bin/sh", "-c", line.replace("\\%", "%")], env={"HOME": there.env["HOME"], "PATH": "/usr/bin:/bin"}, check=True)
        send("killed"); arrives("killed", 20)
        print("ok events wait while the connection is cut or silent, or the server is killed, and the line for cron starts it again")

        (here.dir / "slow").touch(); (here.dir / "off").write_text("first"); send("first"); send("second")
        for text in "second", "first":
            until(lambda: times(text)[1], 20, "Codex does not get it"); link.cut(); time.sleep(3)
            (here.dir / "off").unlink(missing_ok=True); link.open = True
        (here.dir / "slow").unlink(); until(lambda: "waiting" not in there("events"), 20, there("events"))
        (here.dir / "off").touch(); send("later"); time.sleep(3)
        (here.dir / "off").unlink(); arrives("later", 80)
        there("send", "lost", "1:new"); there("send", "lost", "2:old")
        there.fate(r"old \[waiting\]$")
        base = sqlite3.connect(there.dir / "home/daemon.db", timeout=20)
        base.execute("update events set at = at - 8 * 86400000 where id = (select max(id) from events)"); base.commit(); base.close()
        until(lambda: re.search(r"old \[dropped: its session is gone\]", there("events")), 80, there("events"))
        # Both machines count from 1, so what was handed over here is only confirmed here.
        for letter in json.loads(there("letters", "remote-codex")): here("sent", str(letter["id"]))
        here.kill("daemon")
        for f in (here.dir / "home").glob("daemon.*"): f.unlink()
        assert re.search(r"new \[waiting\]", there("events")), there("events")
        assert all(times(text) == (1, 1) for text in sent), [(t, times(t)) for t in sent]
        # A move in the middle of handing one over.
        hold = here.dir / "work/hold"; hold.touch(); (here.dir / "slow").touch()
        for name in "w", "c": there("send", name, "99:moved")
        arrives("moved", 10)
        for f in aside.iterdir(): f.rename(here.dir / "home" / f.name)
        assert "goes on there" in here("install", "opencode"), "it does not say what it leaves behind"
        hold.unlink()
        until(lambda: there("events").count("moved [sent]") == 2, 10, there("events"))
        until(lambda: "old: left" in (here.dir / "heard").read_text(), 20, "what waited here does not come after the move back")
        time.sleep(3)
        assert times("moved") == (1, 1) and (here.dir / "heard").read_text().count("old: left") == 1, times("moved")
        print("ok each came once; Codex gets what it could not take before, and a session gone for a week loses its events")
    finally:
        for p in agents[1:]: p.stdin.close()
        time.sleep(1); agents[0].kill(); agents[3].kill()
        for p in agents: p.wait()
    until(lambda: not here.pids("mcp") + here.pids("listen"), 5, "something still runs here")
    there("install", "server", "--remove"); 
    def ended():
        try: return ask(url, token, order)[0] == 404
        except OSError: return False
    until(ended, 5, "it still answers")
    settings.unlink(); until(lambda: not up(), 5, "it still listens")
    assert "nothing" in here("watching").lower() or "w (lines)" not in here("watching"), "it still asks the server"
    print("ok nothing is left running, and installing it without a server brings it back here")
