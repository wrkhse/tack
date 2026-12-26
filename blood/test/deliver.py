"""What becomes of events: Chauffeur's rules, a model that answers or fails, kills, and the real OpenCode, also when it is off.

    python3 test/deliver.py <folder from build.sh> [rules|model|kills|agent ...]

The models are stand-ins on this machine, and every home is a scratch folder. `agent` needs node and opencode on PATH.
"""
import json, os, random, re, shutil, sqlite3, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

parts = sys.argv[2:] or ["rules", "model", "kills", "agent"]
OUT = Path(sys.argv[1]).resolve()
MODEL = Path(__file__).resolve().parents[2] / "test/conformance/model.mjs"


class Home:
    def __init__(self, tmp):
        self.dir = Path(tmp).resolve()
        for f in "work", "config/chauffeur/events", "config/opencode", "home/tokens", "state", "cache", "data", "tmp": (self.dir / f).mkdir(parents=True)
        for p in "sourcefed", "chauffeur": shutil.copy(OUT / p, self.dir / p)
        self.env = {"HOME": str(self.dir), "SHELL": "/bin/sh", "TMPDIR": str(self.dir / "tmp"), "TACK_HOME": str(self.dir / "home"), "PATH": os.environ["PATH"],
                    **{f"XDG_{k.upper()}_HOME": str(self.dir / k) for k in ("config", "state", "cache", "data")}}
        self.rules = self.dir / "config/chauffeur/events"

    def __call__(self, *args, program="sourcefed", input=None):
        got = run([self.dir / program, *args], env=self.env, cwd=self.dir / "work", input=input, capture_output=True, text=True, timeout=60)
        assert got.returncode == 0, (args, got.stderr)
        return got.stdout.strip()

    def watch(self, name, session="ses_one"):
        order = {"tool": "watch", "args": json.dumps({"name": name}), "by": {"harness": "opencode", "session": session, "id": "c"}}
        assert "watching" in self("call", input=json.dumps(order))

    def fate(self, want, seconds=15):
        """Waits until the last event ends in these words."""
        end = time.time() + seconds
        while True:
            said = self("events").splitlines()[-1]
            if re.search(want, said): return said
            assert time.time() < end, f"want {want}, got: {said}"
            time.sleep(0.05)

    def pids(self, what=""): return [int(p) for p in run(["pgrep", "-f", f"^{re.escape(str(self.dir))}/[a-z]+ {what}"], capture_output=True, text=True).stdout.split()]

    def kill(self, what=""):
        pids = self.pids(what)
        for p in pids:
            try: os.kill(p, 9)
            except ProcessLookupError: pass
        return len(pids)

    def __enter__(self): return self
    def __exit__(self, *_):
        for what in "daemon", "", "": self.kill(what)


def rules(tmp):
    with Home(tmp) as h:
        assert "only kept" in h("watch", "plain")
        h("send", "plain", "1:kept"); h.fate("kept$")
        h.watch("w")
        began = time.time()
        h("send", "w", "1:hello"); h.fate(r"\[waiting\]$")
        took = time.time() - began
        letter, = json.loads(h("letters", "opencode"))
        assert (letter["session"], letter["text"], letter["quiet"]) == ("opencode:ses_one", "w: hello", False), letter
        assert h("letters", "claude") == "[]"
        h("sent", str(letter["id"])); h.fate(r"\[sent\]$")
        assert h("letters", "opencode") == "[]"
        print(f"ok an event without a filter waits for its agent after {took * 1000:.0f} ms, and is sent once")

        (h.rules / "bots.lua").write_text('function event(ctx, e) if e.summary:find("%[bot%]") then return "bot" end end')
        h("install", "opencode", program="chauffeur")
        h("send", "w", "2:[bot] hi"); h.fate(r"\[dropped: chauffeur: bot \(.*bots.lua\)\]$")
        h("send", "w", "3:person"); h.fate(r"person \[waiting\]$")
        (h.rules / "broken.lua").write_text("function event(")
        h("send", "w", "4:[bot] again"); h.fate(r"\[dropped: ")
        h("send", "w", "5:person"); h.fate(r"\[waiting: chauffeur: .*broken.lua: ")
        assert "(Not checked fully. chauffeur: " in json.loads(h("letters", "opencode"))[-1]["text"]
        (h.rules / "broken.lua").write_text("function event() while true do end end")
        h("send", "w", "6:person"); h.fate(r"person \[waiting: chauffeur: .*broken.lua: ", 60)
        (h.rules / "broken.lua").unlink()
        (h.dir / "chauffeur").rename(h.dir / "gone")
        h("send", "w", "7:[bot] unseen"); h.fate(r"\[waiting: chauffeur: no_answer it cannot be started\]$")
        (h.dir / "gone").rename(h.dir / "chauffeur")
        h("install", "opencode", "--remove", program="chauffeur")
        h("send", "w", "8:[bot] unseen"); h.fate(r"\[waiting\]$")
        print("ok a rule drops an event; a broken, an endless and a missing filter let it through with a warning")


class Judge(BaseHTTPRequestHandler):
    say, asked = "0.9", []
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        self.asked.append((self.path, self.headers["x-goog-api-key"] or self.headers["authorization"], body))
        if self.say == "slow": time.sleep(12)
        self.send_response(500 if self.say == "fail" else 200); self.end_headers()
        try: self.wfile.write(b"?" if self.say in ("fail", "slow", "junk") else json.dumps({"answers": {"q": {"type": "noul", "noul": float(self.say)}}}).encode())
        except OSError: pass
    def log_message(self, *_): pass


def model(tmp):
    server = ThreadingHTTPServer(("127.0.0.1", 0), Judge)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with Home(tmp) as h:
        (h.rules / "routine.lua").write_text('function event(ctx, e) if ctx.judge("Routine?", e.summary) > 0.8 then return "routine" end end')
        h("install", "opencode", program="chauffeur")
        h.watch("w")
        h("send", "w", "0:no key"); h.fate("waiting: .*there is no key for the model")
        (h.dir / "home/tokens/model").write_text("secret\n")
        config = h.dir / "home/model.json"
        url = f"http://127.0.0.1:{server.server_port}"
        config.write_text(json.dumps({"url": url}))
        h("send", "w", "1:passed"); h.fate(r"dropped: chauffeur: routine")
        assert Judge.asked[-1] == ("/v1beta/decisions", "secret", {"model": "gemini-decision-2", "input": "passed", "questions": {"q": {"type": "noul", "instructions": "Routine?"}}}), Judge.asked
        Judge.say = "0.1"
        config.write_text(json.dumps({"url": url, "api": "systemone", "model": "jev-latest"}))
        h("send", "w", "2:failed"); h.fate(r"failed \[waiting\]$")
        assert Judge.asked[-1][:2] == ("/v1/systemone", "Bearer secret") and Judge.asked[-1][2]["state"] == "failed", Judge.asked[-1]
        for i, Judge.say in enumerate(["fail", "junk", "slow"]):
            h("send", "w", f"x{i}:unsure"); h.fate(rf'"x{i}".*waiting: chauffeur: .*the model did not answer', 25)
        assert "drop" not in h("try-event", "--summary", "x", program="chauffeur")
        config.write_text("{")
        h("send", "w", "9:last"); h.fate("waiting: .*model.json cannot be read")
        assert "secret" not in h("events")
    server.shutdown()
    print("ok a model drops or lets through, in both dialects; without a key, an answer or in time, the event goes with a warning")


def kills(tmp):
    delivery = "deliver"
    with Home(tmp) as h:
        (h.rules / "odd.lua").write_text('function event(ctx, e) for i = 1, 3e5 do end if tonumber(e.id) % 2 == 1 then return "odd" end end')
        h("install", "opencode", program="chauffeur")
        h.watch("w")
        done, got = threading.Event(), {}

        def agent():
            while not done.is_set():
                for letter in json.loads(h("letters", "opencode")):
                    got.setdefault(letter["id"], []).append(letter["text"])
                    if random.random() < 0.8: h("sent", str(letter["id"]))
                time.sleep(0.05)
        reader = threading.Thread(target=agent); reader.start()
        killed = {"daemon": 0, delivery: 0, "work w": 0}
        n = 0
        while sum(killed.values()) < 150:
            n += 1
            h("send", "w", f"{n}:event {n}")
            what = random.choice(list(killed))
            # Delivering takes a moment, so wait for one to be there.
            for _ in range(20 if what == delivery else 1):
                if caught := h.kill(what): killed[what] += caught; break
        end = time.time() + 400
        while True:
            lines = h("events").splitlines()
            if len(lines) == n and all(re.search(r"\[(sent|dropped: .*)\]$", l) for l in lines): break
            assert time.time() < end, [l for l in lines if "sent" not in l and "dropped" not in l][:5]
            time.sleep(0.5)
        done.set(); reader.join()
        for i, line in enumerate(sorted(lines, key=lambda l: int(l.split('"')[1])), 1):
            assert re.search(rf'"{i}": event {i} ' + (r"\[dropped: chauffeur: odd" if i % 2 else r"\[sent"), line), line
        assert sorted(t for ts in got.values() for t in set(ts)) == sorted(f"w: event {i}" for i in range(2, n + 1, 2))
        assert sqlite3.connect(h.dir / "home/daemon.db").execute("pragma integrity_check").fetchone() == ("ok",)
    assert killed[delivery] > 9, killed
    print(f"ok {killed['daemon']} daemons, {killed[delivery]} deliveries and {killed['work w']} watches killed: {n} events, every odd one dropped and every even one sent")


def first_line(p, pattern):
    said = ""
    while not (found := re.search(pattern, said)):
        more = p.stdout.readline().decode()
        assert more, said
        said += more
    return found[1]


def agent(tmp):
    with Home(tmp) as h:
        (h.rules / "bots.lua").write_text('function event(ctx, e) if e.summary:find("%[bot%]") then return "bot" end end')
        for p in "sourcefed", "chauffeur": h("install", "opencode", program=p)
        code = 'return tools.sourcefed.watch({ name: "builds" })'
        (h.dir / "script.json").write_text(json.dumps([{"name": "execute", "input": {"code": code}}]))
        scripted = Popen(["node", MODEL, h.dir / "script.json", h.dir / "requests.jsonl"], stdout=PIPE)
        base = f"http://127.0.0.1:{first_line(scripted, r'(\d+)')}"
        limits = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
        (h.dir / "config/opencode/opencode.json").write_text(json.dumps({
            "model": "fake/scripted", "update": "disable", "compaction": {"auto": False},
            "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible", "settings": {"baseURL": base + "/v1", "apiKey": "test"}, "models": {"scripted": limits}}}}))
        env = dict(h.env, OPENCODE_DB=str(h.dir / "opencode.sqlite"), OPENCODE_PASSWORD="test")

        def serve():
            log = (h.dir / "server.log").open("ab")
            p = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=h.dir, stdin=DEVNULL, stdout=PIPE, stderr=log, start_new_session=True)
            return p, first_line(p, r"listening on (http:\S+)\n")

        def stop(p): os.killpg(p.pid, 9); p.wait()
        def talk(url, *more):
            got = run(["opencode", "run", "--server", url, "-m", "fake/scripted", *more, "go"], env=env, cwd=h.dir / "work", stdin=DEVNULL, capture_output=True, text=True, timeout=120)
            assert got.returncode == 0, got
            return got
        def requests(): return (h.dir / "requests.jsonl").read_text().count("\n")
        def seen(): return (h.dir / "opencode.sqlite").read_bytes() + ((h.dir / "opencode.sqlite-wal").read_bytes() if (h.dir / "opencode.sqlite-wal").exists() else b"")
        server, url = serve()
        try:
            talk(url)
            assert h("watching") == "builds (lines)", (h.dir / "server.log").read_text()[-3000:]
            before = requests()
            h("send", "builds", "1:Build failed"); h.fate(r"\[sent\]$", 30)
            end = time.time() + 20
            while requests() == before: assert time.time() < end, "the idle agent did not wake"; time.sleep(0.1)
            assert b"builds: Build failed" in seen()
            h("send", "builds", "2:[bot] passed"); h.fate("dropped: chauffeur: bot")
            assert b"[bot] passed" not in seen()
            print("ok opencode: an event reaches the session that watches and wakes it; a dropped one does not")
            stop(server)
            h("send", "builds", "3:While you were away"); h.fate(r"\[waiting\]$")
            time.sleep(1); h.fate(r"\[waiting\]$", 1)
            server, url = serve()
            talk(url)
            h.fate(r"\[sent\]$", 30)
            assert b"builds: While you were away" in seen()
            print("ok opencode: an event waits while it is off, and arrives when the project is opened again")
        finally:
            stop(server); scripted.kill(); scripted.wait()


for part in parts:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)
