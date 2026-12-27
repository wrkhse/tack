"""Another version takes over and gives way again while events come in; what an event's trace says; and old events.

    python3 test/upgrade.py <folder from build.sh> [swap|broken|trace|old ...], with blood on PATH
"""
import json, re, shutil, sqlite3, sys, tempfile, threading, time
from pathlib import Path
from subprocess import run

import background
from background import COUNT, HERE, OUT, Home

parts = sys.argv[2:] or ["swap", "broken", "trace", "old"]
DAY = 24 * 3600 * 1000


def second(tmp):
    """Sourcefed as a later version: it says so, and has a hook."""
    tack = Path(tmp) / "tack"
    shutil.copytree(OUT / "library", tack / "library")
    shutil.copy(OUT / "tack", tack)
    shutil.copytree(HERE / "sourcefed", tack / "sourcefed", ignore=shutil.ignore_patterns("build"))
    source = tack / "sourcefed/sourcefed.blood"
    text = source.read_text()
    assert text.count('"nothing is watched"') == 1
    source.write_text(text.replace('"nothing is watched"', '"nothing, says version 2"') + "\npub fn on_idle(seen: tack.Hook) -> tack.Verdict { tack.Verdict {} }\n")
    got = run([tack / "tack", "build", "sourcefed"], cwd=tack, capture_output=True, text=True)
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
        want = [f"w {i}: line {i}" for i in range(1, sent[0] + 1)]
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
        # The earlier version does this itself, since the one in its place cannot.
        h("rollback", program=kept.with_name("sourcefed.before"))
        assert kept.read_bytes() == good and agents_of(h) == was
        h.until(lambda s: s == "w (lines)", "watching")
        h("send", "w", "1:after"); h.until(lambda s: s == 'w "1": after', "events")
        # Somebody else's file in our place stops nothing else.
        (h.dir / ".claude/skills/sourcefed/.claude-plugin").mkdir(parents=True)
        (h.dir / ".claude/skills/sourcefed/.claude-plugin/plugin.json").write_text("{}")
        h("upgrade")
        assert (h.dir / ".claude/skills/sourcefed/.claude-plugin/plugin.json").read_text() == "{}"
    print("ok after a version that cannot run, the one before it takes its place and the watches go on")


def agents_of(h): return (h.dir / "config/opencode/plugins/sourcefed/index.js").read_text()


def trace(tmp):
    with Home(tmp) as h:
        h("watch", "plain")
        h("send", "plain", "1:kept"); h.until(lambda s: "kept" in s, "events")
        assert re.fullmatch(r"plain 1: kept\n[-\d]+ [:\d]+ UTC: found; it goes to no agent", h("trace", "plain", "1")), h("trace", "plain", "1")
        order = {"tool": "watch", "args": json.dumps({"name": "w"}), "by": {"harness": "opencode", "session": "ses_one", "id": "c"}}
        run([h.program, "call"], input=json.dumps(order), env=h.env, cwd=h.dir / "own", text=True, check=True, capture_output=True)
        h("send", "w", "7:hello"); h.until(lambda s: "[waiting]" in s, "events")
        letter, = json.loads(h("letters", "opencode"))
        h("sent", str(letter["id"])); h("sent", str(letter["id"]))
        said = h("trace", "w", "7").splitlines()
        assert said[0] == "w 7: hello" and [l.split(": ", 1)[1] for l in said[1:]] == ["found, for opencode:ses_one", "offered to the filters", "waiting", "the agent has it"], said
        p = h.start("trace", "w", "8")
        assert "w has no event 8" in p.communicate()[1] and p.returncode == 1
        print("\n".join("   " + l for l in said))
    print("ok a trace shows each step of an event once, with its time")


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


for part in parts:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)
