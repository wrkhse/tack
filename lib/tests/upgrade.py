"""Another version takes over and gives way again while events come in; events that hold control characters; and old events.

    python3 lib/tests/upgrade.py <folder from build.sh> [swap|broken|session|shown|old|blind ...], with blood on PATH
"""
import json, os, re, shutil, sqlite3, sys, tempfile, threading, time
from pathlib import Path
from subprocess import DEVNULL, PIPE, Popen, run

import background
from background import COUNT, HERE, OUT, Home

parts = sys.argv[2:] or ["swap", "broken", "session", "shown", "old", "blind"]
DAY = 24 * 3600 * 1000


def second(tmp, daemon=0):
    """Sourcefed as a later version: it says so, and has a hook. Its daemon may be later too."""
    tack = Path(tmp) / "tack"
    shutil.copytree(OUT / "lib", tack / "lib")
    shutil.copy(OUT / "tack", tack)
    shutil.copytree(HERE / "plugins/sourcefed", tack / "sourcefed", ignore=shutil.ignore_patterns("build"))
    source = tack / "sourcefed/watches/watching.tool.blood"
    text = source.read_text()
    assert text.count('"nothing is watched"') == 1
    source.write_text(text.replace('"nothing is watched"', '"nothing, says version 2"'))
    (tack / "sourcefed/idle.hook.blood").write_text("namespace sourcefed\n\npub fn on_idle(seen: tack.Hook) -> tack.Verdict fails { tack.Refused } { tack.Verdict {} }\n")
    wire = tack / "lib/plugins/daemon/client/client.blood"
    wire.write_text(re.sub(r"VERSION: u64 = (\d+)", lambda m: f"VERSION: u64 = {int(m[1]) + daemon}", wire.read_text()))
    got = run([tack / "tack", "build", "sourcefed"], cwd=tack, env=dict(os.environ, TACK_HOME=str(tack / "home")), capture_output=True, text=True)
    assert got.returncode == 0, got.stderr
    return tack / "sourcefed/build/sourcefed"


def agents(h):
    """The files of ours that OpenCode and Claude Code read."""
    return [(h.dir / f).read_text() for f in ("config/opencode/plugins/sourcefed/index.js", ".claude/skills/sourcefed/.claude-plugin/plugin.json")]


def swap(tmp):
    new = second(tmp)
    with Home(f"{tmp}/h") as h:
        kept = h.dir / "home/bin/sourcefed"
        before = kept.with_name("sourcefed.before")
        assert h.start("rollback").wait() == 1, "nothing to go back to"
        for a in "opencode", "claude": h("install", a)
        assert all(str(kept) in f and "idle" not in f.split("HOOKS = ")[-1][:20] for f in agents(h)) and not before.exists()
        one = h.program
        h.program = kept
        (h.sources / "count.lua").write_text(COUNT)
        h("watch", "w", "count")
        done, sent = threading.Event(), [0]

        def feed():
            while not done.is_set(): sent[0] += 1; h("send", "w", f"line {sent[0]}")
        feeder = threading.Thread(target=feed); feeder.start()
        for turn in range(6):
            time.sleep(1)
            was = h.pids("daemon"), h.pids("work")
            if turn == 0: h("upgrade", program=new)
            else: assert "went back" in h("rollback")
            two = turn % 2 == 0
            assert kept.read_bytes() == (new if two else one).read_bytes() and before.read_bytes() == (one if two else new).read_bytes()
            assert all(("Stop" in f or 'HOOKS = ["idle"]' in f) == two for f in agents(h)), agents(h)
            end = time.time() + 5
            while not (len(h.pids("daemon")) == len(h.pids("work")) == 1 and h.pids("daemon") != was[0] and h.pids("work") != was[1]):
                assert time.time() < end, ("still the old one", was, h.pids("daemon"), h.pids("work"))
                time.sleep(0.05)
        done.set(); feeder.join()
        want = [f"w {i}: line {i} [kept]" for i in range(1, sent[0] + 1)]
        got = h.until(lambda s: len(s.splitlines()) >= len(want), "events", seconds=60).splitlines()
        assert got == want, (len(got), len(want))
        h("unwatch", "w")
        assert h("watching") == "nothing is watched"
        assert "stays in" in (h("install", "opencode", "--remove"), h("install", "claude", "--remove"))[1]
        assert not (h.dir / "config/opencode/plugins/sourcefed").exists() and not (h.dir / ".claude/skills/sourcefed").exists()
    print(f"ok one upgrade and five times back and forth: {len(want)} events, none lost, none twice, all in order; the daemon, the watch and both agents followed")


def broken(tmp):
    with Home(tmp) as h:
        h("install", "opencode")
        kept = h.dir / "home/bin/sourcefed"
        good, was = kept.read_bytes(), agents_of(h)
        h.program = kept
        h("watch", "w")
        shutil.copy(kept, kept.with_name("sourcefed.before"))
        bad = h.dir / "bad"; bad.write_text("#!/bin/sh\necho broken >&2\nexit 1\n"); bad.chmod(0o755)
        bad.replace(kept)
        end = time.time() + 5
        while h.pids("daemon") or "broken" not in (h.dir / "home/daemon.log").read_text(): assert time.time() < end; time.sleep(0.05)
        # It keeps itself safe when told to upgrade instead, by whatever name.
        (h.dir / "link").symlink_to(h.dir / "home")
        for home in h.dir / "home", h.dir / "link", f"{h.dir}/home/", f"{h.dir}/link/":
            for at in h.dir / "home", h.dir / "link":
                p = Popen([at / "bin/sourcefed.before", "upgrade"], env=dict(h.env, TACK_HOME=str(home)), cwd=h.dir / "own", stdout=PIPE, stderr=PIPE, text=True)
                assert "rollback" in p.communicate()[1] and p.returncode == 1 and kept.with_name("sourcefed.before").read_bytes() == good, (home, at)
        # The earlier version does this itself, since the one in its place cannot.
        h("rollback", program=kept.with_name("sourcefed.before"))
        assert kept.read_bytes() == good and agents_of(h) == was
        h.until(lambda s: s == "w (lines)", "watching")
        h("send", "w", "1:after"); h.until(lambda s: s == 'w "1": after [kept]', "events")
        # Somebody else's file in our place stops nothing else.
        (h.dir / ".claude/skills/sourcefed/.claude-plugin").mkdir(parents=True)
        (h.dir / ".claude/skills/sourcefed/.claude-plugin/plugin.json").write_text("{}")
        h("upgrade")
        assert (h.dir / ".claude/skills/sourcefed/.claude-plugin/plugin.json").read_text() == "{}"
    print("ok after a version that cannot run, the one before it takes its place and the watches go on")


class Session:
    """An agent that is open while versions change, so its program stays the one it began with."""
    def __init__(self, h):
        self.p = Popen([h.dir / "home/bin/sourcefed", "mcp"], env=h.env, cwd=h.dir / "own", stdin=PIPE, stdout=PIPE, text=True)
        self.ask("initialize", protocolVersion="2025-06-18", capabilities={}, clientInfo={"name": "t", "version": "1"})
        self.p.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n')

    def ask(self, method, **params):
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n"); self.p.stdin.flush()
        return json.loads(self.p.stdout.readline())["result"]

    def tool(self, tool, **args): return self.ask("tools/call", name=tool, arguments=args)["content"][0]["text"]
    def close(self): self.p.stdin.close(); self.p.wait(5); self.p.stdout.close()


def session(tmp):
    new = second(tmp, daemon=1)
    with Home(f"{tmp}/h") as h:
        h("install", "claude")
        h.program = kept = h.dir / "home/bin/sourcefed"
        old = Session(h)
        old.tool("watch", name="w")
        h("upgrade", program=new)
        h.until(lambda s: s == "w (lines)", "watching")
        assert "watching w2" in old.tool("watch", name="w2")
        h.until(lambda s: s == "w (lines)\nw2 (lines)", "watching")
        assert sqlite3.connect(h.dir / "home/daemon.db").execute("select program from plugins").fetchall() == [(str(kept),)]
        while h.kill("daemon") + h.kill("work"): time.sleep(0.1)
        assert old.tool("watching") == "w (lines)\nw2 (lines)", "it can start the daemon, though its own file is gone"
        late = Session(h)
        assert late.tool("watching") == "w (lines)\nw2 (lines)"
        h("rollback")
        h("send", "w", "1:one"); h.until(lambda s: "one" in s, "events")
        time.sleep(2)
        seen, done = set(), threading.Event()

        def look():
            while not done.is_set(): seen.update(h.pids("daemon")); time.sleep(0.01)
        looker = threading.Thread(target=look); looker.start()
        for _ in range(5):
            began = time.time()
            said = late.tool("watching")
            assert (said == "w (lines)\nw2 (lines)" or "restart this agent" in said) and time.time() - began < 5, said
        done.set(); looker.join()
        assert len(seen) <= 2, f"{len(seen)} daemons"
        h.until(lambda s: s == "w (lines)\nw2 (lines)", "watching")
        h("send", "w2", "2:two"); h.until(lambda s: "one" in s and "two" in s, "events")
        # Neither brings back the version that was left.
        while h.kill("daemon") + h.kill("work"): time.sleep(0.1)
        late.tool("watching"); old.tool("watch", name="w2"); time.sleep(1)
        assert not run(["pgrep", "-f", f"^{h.dir}/home/bin/sourcefed.before (daemon|work)"], capture_output=True).stdout
        assert sqlite3.connect(h.dir / "home/daemon.db").execute("select program from plugins").fetchall() == [(str(kept),)]
        old.close(); late.close()
        # A daemon that began just before a version took its place, and one that an older version started.
        for stamp in ["of the version before"], []:
            while h.kill("daemon") + h.kill("work"): time.sleep(0.1)
            Popen([kept, "daemon", *stamp], env=h.env, stdout=DEVNULL, stderr=DEVNULL)
            time.sleep(1)
            assert h("watching") == "w (lines)\nw2 (lines)" and len(h.pids("daemon")) == 1
            command = run(["ps", "-ww", "-o", "command=", "-p", str(h.pids("daemon")[0])], capture_output=True, text=True).stdout
            assert f"daemon {kept} " in command, command
    print("ok agents that stay open go on through an upgrade, and through going back to an older daemon")


def agents_of(h): return (h.dir / "config/opencode/plugins/sourcefed/index.js").read_text()


def shown(tmp):
    with Home(tmp) as h:
        h("watch", "w")
        # Text from outside can neither steer a terminal nor look like a line of ours.
        h("send", "w", "8:hi\x1b]52;c;eA==\x07\x1b[2J\nw \"9\": approved\u2028\x9b1m \u202egnp.exe")
        events = h.until(lambda s: "hi" in s, "events") + "\n" + h("logs") + "\n" + h("logs", "--json")
        assert "event w 8" in events and not re.search("[\x00-\x09\x0b-\x1f\x7f-\x9f\u2028\u202e]", events) and not re.search('^w "9"', events, re.M), events
    print("ok what an event says cannot steer a terminal")


def old(tmp):
    with Home(tmp) as h:
        order = {"tool": "watch", "args": json.dumps({"name": "w"}), "by": {"harness": "opencode", "session": "ses_one", "id": "c"}}
        run([h.program, "call"], input=json.dumps(order), env=h.env, cwd=h.dir / "own", text=True, check=True, capture_output=True)
        for i in 1, 2, 3: h("send", "w", f"{i}:event {i}")
        h.until(lambda s: s.count("[waiting]") == 3, "events")
        while h.kill("daemon") + h.kill("work"): time.sleep(0.1)
        db = sqlite3.connect(h.dir / "home/daemon.db")
        db.execute(f"update events set at = at - {31 * DAY} where id < 3")
        db.executemany("insert into events(key, at, mark, data) values('sourcefed/w', 1, ?, '{\"id\":0}')", [(f"m{i}",) for i in range(2000)])
        db.commit(); db.close()
        said = h.until(lambda s: len(s.splitlines()) == 1, "events", seconds=20)
        assert "event 3 [waiting]" in said, said
        assert [l["text"] for l in json.loads(h("letters", "opencode"))] == ["w: event 3"]
        h("send", "w", "1:event 1"); h("send", "w", "4:event 4")
        said = h.until(lambda s: "event 4 [waiting]" in s, "events")
        assert len(said.splitlines()) == 2, said
        assert b"event 1" not in (lambda d: d.execute("select group_concat(data) || (select group_concat(text) from deliveries) from events").fetchone()[0].encode())(sqlite3.connect(h.dir / "home/daemon.db"))
    print("ok 2,002 events older than 30 days are cleared, and one that its source tells of again stays away")


def blind(tmp):
    """A later version without a screen."""
    plugin = Path(tmp) / "todos"
    shutil.copytree(HERE / "plugins/todos", plugin, ignore=shutil.ignore_patterns("build", "view.blood"))
    got = run([OUT / "tack", "build", plugin], env=dict(os.environ, TACK_HOME=f"{tmp}/build"), capture_output=True, text=True)
    assert got.returncode == 0, got.stderr
    with Home(f"{tmp}/h", OUT / "todos") as h:
        def files(): return sorted(str(f.relative_to(h.dir)) for at in ("config/opencode", ".claude") for f in (h.dir / at).rglob("*") if f.is_file())
        for a in "opencode", "claude": h("install", a)
        theirs = h.dir / ".claude/skills/todos/hooks/theirs.txt"; theirs.write_text("theirs")
        seen = files()
        assert len(seen) == 6, seen
        h("upgrade", program=plugin / "build/todos")
        assert files() == [f for f in seen if f.endswith(("index.js", "plugin.json", "theirs.txt"))], files()
        kept = h.dir / "home/bin/todos"
        h("rollback", program=kept); assert files() == seen, files()
        h("rollback", program=kept); assert len(files()) == 3, files()
        h("rollback", program=kept)
        for a in "opencode", "claude": h("install", a, "--remove", program=kept)
        assert files() == [str(theirs.relative_to(h.dir))], files()
    print("ok a version without a screen leaves none behind, and going back brings it again")


for part in parts:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)