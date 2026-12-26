"""The shared daemon and Sourcefed: races, 400 kills, a newer daemon, bad scripts, and which script counts.

    python3 test/background.py <folder from build.sh>, with blood on PATH
"""
import collections, json, os, random, re, shutil, signal, sqlite3, sys, tempfile, threading, time
from pathlib import Path
from subprocess import PIPE, Popen, run

HERE = Path(__file__).resolve().parent.parent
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

    def pids(self, what): return [int(p) for p in run(["pgrep", "-f", f"^{re.escape(str(self.dir))}/[a-z0-9]+ {what}"], capture_output=True, text=True).stdout.split()]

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
        for what in "daemon", "work", "daemon", "work": self.kill(what)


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
        want = [f'{n} "{i}": event {i}' for n in ("a", "b") for i in range(1, sent[n] + 1)]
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
    shutil.copytree(OUT / "library", tack / "library")
    shutil.copy(OUT / "tack", tack)
    shutil.copytree(HERE / "sourcefed", tack / "sourcefed", ignore=shutil.ignore_patterns("build"))
    wire = tack / "library/daemon/daemon.blood"
    text = wire.read_text()
    version = int(re.search(r"VERSION: u64 = (\d+)", text)[1])
    wire.write_text(text.replace(f"VERSION: u64 = {version}", f"VERSION: u64 = {version + 1}"))
    got = run([tack / "tack", "build", "sourcefed"], cwd=tack, capture_output=True, text=True)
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
    print("ok a newer daemon takes over; 200 events from old and new programs, and the old go on using it")


def scripts(tmp):
    with Home(tmp) as h:
        h("watch", "good")
        broken, endless = h.sources / "broken.lua", h.sources / "endless.lua"
        broken.write_text("function source(")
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
        def last(want): h.until(lambda s: s.splitlines()[-1].endswith(want), "events", seconds=5)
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
        for pid in h.pids("daemon") + h.pids("work"):
            assert "AGENT_SECRET" not in run(["ps", "-Eww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout
        print("ok nothing of the caller's environment reaches the daemon or a watch")


for part in sys.argv[2:] or ["races", "newer", "scripts", "kills"]:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)
