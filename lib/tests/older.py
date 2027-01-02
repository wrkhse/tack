"""From the last version whose daemon was in every plugin, with events arriving all along: each comes once, and watches stay.

    python3 lib/tests/older.py <folder from build.sh>

It builds that version from its commit, once, and keeps it in the same folder. Its plugin is Sourcefed, so the fixture `feed`
is built under that name to take its place. Needs node, and blood on PATH.
"""
import os, re, shutil, socket, sys, tempfile, threading, time
from pathlib import Path
from subprocess import DEVNULL, PIPE, Popen, run

sys.argv = [*sys.argv[:2], "none"]
from deliver import OPENCODE, OUT, Home, refuses, until

COMMIT, BLOOD = "905db359", "0.0.25"
OLD = OUT / f"older-{COMMIT}"
NAME = "sourcefed"
KEPT = f"home/bin/{NAME}"


def older():
    if (OLD / NAME).exists(): return
    with tempfile.TemporaryDirectory() as tmp:
        code = run(["git", "archive", COMMIT], cwd=Path(__file__).parents[2], stdout=PIPE, check=True).stdout
        run(["tar", "-x", "-C", tmp], input=code, check=True)
        env = dict(os.environ, BLOOD_TOOLCHAIN=BLOOD, BLOOD_TOOLCHAIN_AUTO="1", TACK_HOME=f"{tmp}/home")
        run(["./build.sh", f"{tmp}/built"], cwd=tmp, env=env, stdout=DEVNULL, check=True)
        shutil.copytree(f"{tmp}/built", OLD, dirs_exist_ok=True)


def newer(tmp):
    """The fixture as the next version of that plugin."""
    folder = Path(tmp) / NAME
    shutil.copytree(Path(__file__).parent / "fixtures/feed", folder, ignore=shutil.ignore_patterns("build"))
    run([OUT / "tack", "build", folder], env=dict(os.environ, TACK_HOME=f"{tmp}/home"), stdout=DEVNULL, check=True)
    return folder / "build" / NAME


class Machine(Home):
    def __init__(self, tmp):
        super().__init__(tmp)
        shutil.copy(OLD / NAME, self.dir)

    def __call__(self, *args, program=NAME, **more): return super().__call__(*args, program=program, **more)

    def upgrade(self):
        shutil.copy(NEW, self.dir / "newer")
        self("upgrade", program="newer")
        time.sleep(4)


class Agent:
    """A session of OpenCode with the script that is installed now."""
    def __init__(self, h, name):
        at = h.dir / name
        at.mkdir()
        shutil.copy(h.dir / "config/opencode/plugins" / NAME / "index.js", at / "index.mjs")
        (at / "try.mjs").write_text(OPENCODE)
        self.said = at / "heard"
        self.p = Popen(["node", at / "try.mjs"], env=h.env, cwd=h.dir / "work", stdout=self.said.open("w"), stderr=DEVNULL)

    def heard(self): return [l for l in self.said.read_text().splitlines() if l.startswith("w: ")]
    def __enter__(self): return self
    def __exit__(self, *_): self.p.kill(); self.p.wait()


class Feed:
    """Events for the watch `w`, one after another, until the block ends."""
    def __init__(self, h): self.h, self.sent, self.on = h, [], True

    def go(self):
        while self.on:
            n = len(self.sent) + 1
            self.h("send", "w", f"{n}:line {n}")
            self.sent.append(f"w: line {n}")
            time.sleep(0.05)

    def __enter__(self):
        self.t = threading.Thread(target=self.go)
        self.t.start(); time.sleep(3)
        return self

    def __exit__(self, *_): self.on = False; self.t.join()


def once(feed, agent):
    until(lambda: len(set(agent.heard())) >= len(feed.sent), 60, "some never came")
    time.sleep(3)
    heard = agent.heard()
    assert sorted(heard) == sorted(feed.sent), (len(heard), len(feed.sent), [l for l in set(heard) if heard.count(l) > 1][:5])
    return len(heard)


def goes_on(at, here):
    """The script of the new version hears events too."""
    with Agent(here, "after") as agent:
        time.sleep(1)
        at("send", "w", "x:after", program=KEPT)
        until(lambda: "w: after" in agent.heard(), 20, "the new script hears nothing")


older()
scratch = tempfile.TemporaryDirectory(dir="/tmp")
NEW = newer(scratch.name)
with tempfile.TemporaryDirectory(dir="/tmp") as tmp, Machine(Path(tmp) / "h") as h:
    h("install", "opencode"); h.watch("w"); h.watch("kept", "ses_off")
    h("send", "kept", "1:waits"); h.fate(r"waits \[waiting\]$")
    with Agent(h, "before") as agent:
        with Feed(h) as feed:
            daemon = h.pids("daemon")
            h.upgrade()
            assert len(h.pids("daemon")) == 1 and h.pids("daemon") != daemon and len(h.pids("work")) == 2
        count = once(feed, agent)
    watched = "kept (lines)\nw (lines)"
    assert h("watching", program=KEPT) == watched
    goes_on(h, h)
    panel = h.dir / "config/opencode/plugins" / NAME / "tui.tsx"
    assert panel.exists()
    h("rollback", program=KEPT)
    assert not panel.exists(), "it would start a screen that the version before does not have"
    assert h("watching", program=KEPT) == watched and "server --help" not in refuses(h, "install", "server", "--listen", "x", program=KEPT)
    h("rollback", program=KEPT)
    assert panel.exists(), "forward again brings no screen back"
    print(f"ok on one machine {count} events came once each, to a session that stayed open; the watches are kept, also after going back")

for first in "here", "there":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, Machine(Path(tmp) / "there") as there, Machine(Path(tmp) / "here") as here:
        with socket.create_server(("127.0.0.1", 0)) as s: url = f"127.0.0.1:{s.getsockname()[1]}"
        token = re.search(r"token is (\w+)", there("install", "server", "--listen", url))[1]
        here("install", "opencode", "--server", f"http://{url}", "--folder", str(there.dir / "work"), input=token + "\n")
        here.watch("w")
        files = there.dir / "home/server.json", here.dir / f"home/servers/{NAME}.json"
        saved = [f.read_bytes() for f in files]
        with Agent(here, "before") as agent:
            with Feed(there) as feed:
                for h in (here, there) if first == "here" else (there, here):
                    h.upgrade()
                    assert here("watching", program=KEPT) == "w (lines)" and not (here.dir / "home/daemon.db").exists()
            count = once(feed, agent)
        assert [f.read_bytes() for f in files] == saved, "the address or the token changed"
        goes_on(there, here)
        assert "goes on there" in here("server", "leave", program=KEPT)
        there("server", "close", program=KEPT)
        print(f"ok with a server, when the one {first} is upgraded first, {count} events came once each, and nobody sets up again")
