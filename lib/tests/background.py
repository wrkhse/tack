"""The shared daemon and Sourcefed: races, 400 kills, a newer daemon, bad scripts, and which script counts.

    python3 lib/tests/background.py <folder from build.sh>, with blood on PATH
"""
import collections, errno, fcntl, json, os, random, re, shutil, signal, socket, sqlite3, sys, tempfile, threading, time
from pathlib import Path
from subprocess import PIPE, Popen, run

HERE = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]).resolve()
SEED = random.randrange(10**6)
random.seed(SEED)


class Home:
    def __init__(self, tmp, program=OUT / "sourcefed"):
        self.dir = Path(tmp).resolve()
        (self.dir / "own").mkdir(parents=True, exist_ok=True)
        # A copy of its own, so that only this home's programs are found and killed.
        self.program = self.dir / "sourcefed"
        shutil.copy(program, self.program)
        self.env = {"HOME": str(self.dir), "XDG_CONFIG_HOME": str(self.dir / "config"), "TACK_HOME": str(self.dir / "home"), "PATH": os.environ["PATH"], "AGENT_SECRET": "s"}
        self.sources = self.dir / "config/sourcefed/sources"
        self.sources.mkdir(parents=True, exist_ok=True)

    def start(self, *args, program=None, cwd=None): return Popen([program or self.program, *args], env=self.env, cwd=cwd or self.dir / "own", stdout=PIPE, stderr=PIPE, text=True)

    def __call__(self, *args, **more):
        p = self.start(*args, **more)
        said, wrong = p.communicate(timeout=30)
        assert p.returncode == 0, (args, wrong)
        return said.strip()

    def pids(self, what): return [int(p) for p in run(["pgrep", "-f", f"^{re.escape(str(self.dir))}/(home/bin/)?[a-z0-9]+ {what}"], capture_output=True, text=True).stdout.split()]

    def kill(self, what):
        killed = 0
        for pid in self.pids(what):
            try: os.kill(pid, signal.SIGKILL); killed += 1
            except ProcessLookupError: pass
        return killed

    def until(self, want, *args, seconds=12):
        end = time.time() + seconds
        while True:
            said = self(*args)
            if want(said): return said
            assert time.time() < end, f"{args} still says: {said}"
            time.sleep(0.1)

    def __enter__(self): return self
    def __exit__(self, *_):
        # A program that is ending may start the daemon once more.
        while self.kill(""): time.sleep(0.1)


def races(tmp):
    slowest = 0
    for i in range(50):
        with Home(f"{tmp}/{i}") as h:
            began = time.time()
            for p in [h.start("watch", f"w{n}") for n in range(20)]: assert p.wait(20) == 0, p.stderr.read()
            slowest = max(slowest, time.time() - began)
            assert len(h("watching").splitlines()) == 20
            time.sleep(0.05)
            assert len(h.pids("daemon")) == 1, h.pids("daemon")
    print(f"ok 50 times 20 programs at once: always one daemon, slowest {slowest * 1000:.0f} ms")


COUNT = 'function source(ctx, state) while true do local line = ctx.receive() state.n = (state.n or 0) + 1 ctx.emit({ id = state.n, summary = line }) end end'


def lost(tmp):
    """A relay between the programs and the daemon that throws away a third of the answers."""
    with Home(tmp) as h:
        (h.sources / "count.lua").write_text(COUNT)
        h("watch", "w", "count")
        sock = h.dir / "home/daemon.sock"
        sock.rename(h.dir / "home/real.sock")
        relay = socket.socket(socket.AF_UNIX)
        relay.bind(str(sock)); relay.listen(64)
        dropped = collections.Counter()

        def pump():
            while True:
                client, _ = relay.accept()
                with client, client.makefile("rb") as c, socket.socket(socket.AF_UNIX) as daemon:
                    asked = c.readline()
                    daemon.connect(str(h.dir / "home/real.sock")); daemon.sendall(asked)
                    with daemon.makefile("rb") as d: reply = d.readline()
                    order = json.loads(asked)["order"]
                    if random.random() > 1 / 3: client.sendall(reply)
                    else: dropped[order if isinstance(order, str) else next(iter(order))] += 1
        threading.Thread(target=pump, daemon=True).start()
        for i in range(1, 61): h("send", "w", f"line {i}")
        want = [f"w {i}: line {i} [kept]" for i in range(1, 61)]
        got = h.until(lambda s: len(s.splitlines()) >= 60, "events").splitlines()
        time.sleep(1)
        assert got == want and h("events").splitlines() == want, got
        assert dropped["Send"] and dropped["Receive"] and dropped["Save"], dropped
    print(f"ok {sum(dropped.values())} answers thrown away: 60 lines counted, each once")


def ask(order, version=1): return json.dumps({"version": version, "id": "x", "plugin": "sourcefed", "program": "", "name": "", "token": "", "order": order}).encode() + b"\n"


def few(tmp):
    """The daemon has the limit of the program that starts it."""
    with Home(tmp) as h:
        assert run(["sh", "-c", 'ulimit -n 64; exec "$0" watch w', h.program], env=h.env, cwd=h.dir / "own", capture_output=True).returncode == 0
        daemon = h.pids("daemon")
        silent = [socket.socket(socket.AF_UNIX) for _ in range(70)]
        for s in silent: s.connect(str(h.dir / "home/daemon.sock"))
        time.sleep(1)
        assert h.pids("daemon") == daemon, "the daemon ended"
        for s in silent: s.close()
        assert "w" in h("watching") and h.pids("daemon") == daemon
    print("ok 70 silent callers do not end a daemon that may open 64 files")


def let_go(s):
    """Whether the daemon closed this caller. macOS may say so with ENOTCONN."""
    s.settimeout(1)
    try: return s.recv(1) == b""
    except OSError as e: return isinstance(e, ConnectionResetError) or e.errno == errno.ENOTCONN


def stalls(tmp):
    with Home(tmp) as h:
        h("watch", "w")
        sock = str(h.dir / "home/daemon.sock")
        def quick(why):
            began = time.time(); h("watching"); took = time.time() - began
            assert took < 0.5, (why, took)
        def callers(n):
            all = [socket.socket(socket.AF_UNIX) for _ in range(n)]
            for s in all: s.connect(sock)
            return all
        slow, done = callers(20), threading.Event()
        def dribble():
            while not done.wait(0.3):
                for s in slow:
                    try: s.sendall(b"x")
                    except OSError: pass
        dribbling = threading.Thread(target=dribble, daemon=True); dribbling.start()
        time.sleep(0.1); quick("requests that never end")
        time.sleep(10.5)
        done.set(); dribbling.join()
        for s in slow: assert let_go(s), "one that never asks is let go"; s.close()
        big = "y" * 1_000_000
        for i in range(20): feed(h, "w", f"{i}:{big}")
        h.until(lambda s: s.count("\n") == 19, "events", seconds=60)
        late = callers(1)[0]
        time.sleep(6)
        deaf = callers(20)
        for s in [late, *deaf]: s.sendall(ask({"Events": {"after": 0}}))
        time.sleep(0.1); quick("answers nobody reads")
        whole = deaf[0].makefile("rb").readline()
        assert len(json.loads(whole)["Events"]["events"]) == 1 and len(whole) > 1_000_000, whole[:200]
        time.sleep(5)
        assert late.makefile("rb").readline() == whole, "taking an answer has a time of its own"
        time.sleep(5.5)
        deaf[1].settimeout(1); part = deaf[1].makefile("rb").read()
        assert part and len(part) < len(whole), ("one that never reads is let go", len(part))
        began = time.time()
        with callers(1)[0] as endless:
            endless.settimeout(5)
            try: endless.sendall(b"x" * 5_000_000); left = endless.recv(1)
            except OSError as e:
                if not isinstance(e, (BrokenPipeError, ConnectionResetError)) and e.errno != errno.ENOTCONN: raise
                left = b""
            assert left == b"" and time.time() - began < 9, "a request without an end is let go before its time is up"
        for s in deaf: s.close()
        quick("callers that left")
        nameless = callers(40)
        for s in nameless: s.sendall(ask("List", version=999))
        for s in nameless: assert let_go(s), "a newer program without a name is let go"; s.close()
        quick("newer programs without a name")
        print("ok 20 slow and 20 deaf callers hold nobody up; 20 MB of events come in pages")
        got = feed(h, "w", "z" * 5_000_000, ok=False)
        assert "at most 4 MB" in got, got
        h.program.rename(h.dir / "moved")
        h.program = h.dir / "moved"
        h.kill("work")
        h.until(lambda s: "sourcefed cannot be started" in s, "watching")
        print("ok a line too big is refused; a program that is gone is reported")

    with Home(tmp + "/two") as h:
        h("watch", "w")
        time.sleep(0.5)
        with next((h.dir / "home").glob("work-*.lock")).open() as lock:
            try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB); raise SystemExit("a running watch has no lock")
            except BlockingIOError: pass
            # A watch may start the daemon once more before it is killed itself.
            while h.kill("daemon") + h.kill("work"): time.sleep(0.1)
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            h("send", "w", "1:one")
            time.sleep(2)
            assert (h("events"), len(h.pids("work"))) == ("no events", 1)
        h.until(lambda s: s == 'w "1": one [kept]', "events", seconds=3)
        print("ok work waits for a program left over from a killed daemon")

    with Home(tmp + "/bad") as h:
        (h.dir / "home").mkdir(); (h.dir / "home/daemon.db").write_text("not a database" * 100)
        p = h.start("watching"); wrong = p.communicate(timeout=30)[1]
        assert p.returncode == 1 and "daemon.log ends with: Error: " in wrong, wrong
        h.env["TACK_HOME"] = str(h.dir / ("long" * 30))
        p = h.start("watching"); wrong = p.communicate(timeout=30)[1]
        assert p.returncode == 1 and "too long a path" in wrong, wrong
        print("ok a broken database and a path too long say so")


def idle(tmp):
    with Home(tmp) as h:
        h("watching"); began = time.time(); daemon = h.pids("daemon")
        time.sleep(55)
        with socket.socket(socket.AF_UNIX) as s:
            s.connect(str(h.dir / "home/daemon.sock"))
            s.sendall(json.dumps({"version": 1, "id": "x", "plugin": "sourcefed", "program": "", "name": "", "token": "", "order": "List"}).encode())
            time.sleep(7); s.sendall(b"\n")
            assert "Works" in json.loads(s.makefile("rb").readline()) and h.pids("daemon") == daemon
        print(f"ok a daemon about to end after {time.time() - began:.0f} idle seconds first hears who is still asking")


def feed(h, name, line, ok=True):
    """Through MCP, since a command line cannot carry a big line."""
    asks = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}, {"jsonrpc": "2.0", "method": "notifications/initialized"}, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "send", "arguments": {"name": name, "line": line}}}]
    said = run([h.program, "mcp"], env=h.env, cwd=h.dir / "own", input="".join(json.dumps(a) + "\n" for a in asks), capture_output=True, text=True).stdout
    assert not ok or '"text":"sent"' in said, said[:500]
    return said


def kills(tmp):
    with Home(tmp) as h:
        for name in "a", "b": h("watch", name)
        sent, done = collections.Counter(), threading.Event()

        def feed(name):
            while not done.is_set():
                sent[name] += 1
                h("send", name, f"{sent[name]}:event {sent[name]}")
        feeders = [threading.Thread(target=feed, args=(n,)) for n in ("a", "b")]
        for f in feeders: f.start()
        killed = collections.Counter()
        while sum(killed.values()) < 400:
            time.sleep(random.uniform(0.02, 0.12))
            what = "work" if random.random() < 0.1 else "daemon"
            killed[what] += h.kill(what)
        done.set()
        for f in feeders: f.join()
        want = [f'{n} "{i}": event {i} [kept]' for n in ("a", "b") for i in range(1, sent[n] + 1)]
        got = h.until(lambda said: len(said.splitlines()) >= len(want), "events", seconds=60).splitlines()
        assert sorted(got) == sorted(want), f"seed {SEED}: {len(got)} of {len(want)}"
        for n in "a", "b": assert [l for l in got if l.startswith(n)] == [l for l in want if l.startswith(n)], "in order"
        assert h("watching") == "a (lines)\nb (lines)" and len(h.pids("work")) == 2 and len(h.pids("daemon")) == 1
        db = sqlite3.connect(h.dir / "home/daemon.db")
        assert db.execute("pragma integrity_check").fetchone() == ("ok",) and db.execute("select count(*) from lines").fetchone() == (0,)
    print(f"ok {killed['daemon']} daemons and {killed['work']} watches killed: {len(want)} events, none lost, none twice, all in order")


def newer(tmp):
    """The same plugin, built with a library whose daemon has a higher version."""
    tack = Path(tmp) / "tack"
    shutil.copytree(OUT / "lib", tack / "lib")
    shutil.copy(OUT / "tack", tack)
    shutil.copytree(HERE / "plugins/sourcefed", tack / "sourcefed", ignore=shutil.ignore_patterns("build"))
    wire = tack / "lib/plugins/daemon/client/client.blood"
    text = wire.read_text()
    version = int(re.search(r"VERSION: u64 = (\d+)", text)[1])
    wire.write_text(text.replace(f"VERSION: u64 = {version}", f"VERSION: u64 = {version + 1}"))
    got = run([tack / "tack", "build", "sourcefed"], cwd=tack, env=dict(os.environ, TACK_HOME=str(tack / "home")), capture_output=True, text=True)
    assert got.returncode == 0, got.stderr
    with Home(f"{tmp}/h") as h:
        new = h.dir / "newer"
        shutil.copy(tack / "sourcefed/build/sourcefed", new)
        h("watch", "w")
        first, = h.pids("daemon")
        old = [h.start("send", "w", f"o{i}:old") for i in range(100)]
        fresh = [h.start("send", "w", f"n{i}:new", program=new) for i in range(100)]
        for p in old + fresh: assert p.wait(30) == 0, p.stderr.read()
        said = h.until(lambda s: len(s.splitlines()) >= 200, "events")
        assert len(said.splitlines()) == 200
        now, = h.pids("daemon")
        assert now != first and "newer" in run(["ps", "-o", "command=", "-p", str(now)], capture_output=True, text=True).stdout
        h("send", "w", "last:old program, new daemon")
        assert h.pids("daemon") == [now]
        # The old program comes first, while the work is with the new one.
        h("watch", "w", program=new)
        for _ in range(5):
            while h.kill("daemon") + h.kill("work"): time.sleep(0.05)
            began = time.time()
            assert h("watching") == "w (lines)" and time.time() - began < 5, time.time() - began
            time.sleep(1.5)
            assert len(h.pids("daemon")) == len(h.pids("work")) == 1
    print("ok a newer daemon takes over; 200 events from old and new programs, and the old go on using it")


def scripts(tmp):
    with Home(tmp) as h:
        h("watch", "good")
        broken, endless = h.sources / "broken.lua", h.sources / "endless.lua"
        broken.write_text("function source(")
        p = h.start("watch", "broken", "broken")
        assert p.wait() == 1 and "broken.lua: " in p.stderr.read()
        broken.write_text("function source() missing() end")
        endless.write_text("function source() while true do end end")
        for n in "broken", "endless": h("watch", n, n)
        h.until(lambda s: "broken.lua: script_failed" in s and "endless.lua: script_failed" in s, "watching", seconds=30)
        h("send", "good", "1:still here")
        h.until(lambda s: "still here" in s, "events", seconds=3)
        broken.write_text('function source(ctx) ctx.emit({ id = "fixed", summary = "fixed" }) ctx.sleep(100) end')
        h.until(lambda s: "fixed" in s, "events")
        h.until(lambda s: "broken (broken)\n" in s + "\n", "watching")
        for n in "broken", "endless", "good": h("unwatch", n)
        time.sleep(0.2)
        assert h("watching") == "nothing is watched" and not h.pids("work")
        print("ok a broken and an endless script stop only their own watch; a fix counts at once")

        def says(what, extra=""): return f'function source(ctx, state) state.n = (state.n or 0) + 1 ctx.emit({{ id = "{what}" .. state.n, summary = "{what} " .. state.n }}) {extra} ctx.sleep(100) end'
        def last(want): h.until(lambda s: s.splitlines()[-1].endswith(f"{want} [kept]"), "events", seconds=5)
        project = h.dir / "project"
        inner = project / "inner"
        inner.mkdir(parents=True)
        (project / ".git").mkdir()
        mine = h.sources / "who.lua"
        root, deep = project / ".sourcefed/sources/who.lua", inner / ".sourcefed/sources/who.lua"
        for f in root, deep: f.parent.mkdir(parents=True)
        root.write_text(says("root"))
        p = h.start("watch", "w", "who", cwd=inner)
        assert p.wait() == 1 and "there is no sources/who.lua" in p.stderr.read(), "not trusted yet"
        mine.write_text(says("home"))
        h("watch", "w", "who", cwd=inner)
        last("home 1")
        h("trust", cwd=project)
        last("root 2")
        deep.write_text(says("deep", 'error("late")'))
        h.until(lambda s: "late" in s, "watching")
        last("root 2")
        deep.write_text(says("deep"))
        last("deep 3")
        deep.write_text("function source(")
        h.until(lambda s: "deep" not in s and "inner" in s, "watching")
        root.unlink(); deep.unlink()
        last("home 4")
        mine.unlink()
        h.kill("work")
        h.until(lambda s: "there is no sources/who.lua" in s, "watching")
        h("trust", "--remove", cwd=project)
        print("ok the nearest trusted script counts, takes over while running, and keeps its state")
        good = COUNT.replace("line })", "'v1 ' .. line })")
        root.write_text(good)
        h("trust", cwd=project)
        h("watch", "r", "who", cwd=project)
        h("send", "r", "a"); last("v1 a")
        root.write_text("function source(")
        h.until(lambda s: "who.lua: " in s.split("r (who)")[1], "watching")
        h("send", "r", "b"); last("v1 b")
        root.write_text(good)
        h.until(lambda s: "r (who)\n" in s + "\n", "watching")
        h("trust", "--remove", cwd=project)
        h("send", "r", "c")
        time.sleep(2.5)
        assert "v1 c" not in h("events")
        spaced = h.dir / "project "
        (spaced / ".git").mkdir(parents=True)
        h("trust", cwd=spaced)
        time.sleep(2)
        assert "v1 c" not in h("events")
        h("trust", cwd=project)
        last("v1 c")
        print("ok a mistake keeps the old version running; a project no longer trusted stops at once, and its lines wait")
        for pid in h.pids("daemon") + h.pids("work"):
            assert "AGENT_SECRET" not in run(["ps", "-Eww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
        print("ok nothing of the caller's environment reaches the daemon or a watch")


def many(tmp):
    with Home(tmp) as h:
        for n in range(200): h("watch", f"w{n}", "schedule", '{"cron": "0 0 1 1 *", "job": "x"}')
        def used():
            pid, = h.pids("daemon")
            said = run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
            return sum(float(part) * 60**i for i, part in enumerate(reversed(said.split(":"))))
        time.sleep(8)
        assert len(h.pids("work")) == 200
        before = used(); time.sleep(10); took = used() - before
        assert took < 2, took
    print(f"ok 200 watches with nothing to do: the daemon works {took:.1f} s of 10")


for part in [] if __name__ != "__main__" else sys.argv[2:] or ["races", "newer", "scripts", "lost", "stalls", "few", "idle", "many", "kills"]:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)
