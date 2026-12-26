"""Monitors in a running daemon: side by side, hostile, rate limited, and killed at any moment.

    python3 test/watch.py <folder from build.sh>
"""
import json, os, random, signal, sys, tempfile, time
from pathlib import Path
from subprocess import DEVNULL, Popen, run

BIN = str(Path(sys.argv[1]).resolve() / "tack")
CURL = """#!/bin/sh
sleep 1
printf '{"status":302,"headers":{"location":["https://evil.example/"]}}' >&2
"""
HOSTILE = {
    "loop": ("while true do end", "maximum execution steps"),
    "memory": ("local s = 'x' while true do s = s .. s end", ""),
    "recursion": ("local function f() return 1 + f() end return f()", ""),
    "other_host": ("http('https://evil.example/', {})", "does not allow requests to evil.example"),
    "suffix_host": ("http('https://allowed.example.evil.example/', {})", "does not allow"),
    "user_host": ("http('https://allowed.example@evil.example/', {})", "does not allow"),
    "backslash_host": ("http('https://allowed.example\\\\@evil.example/', {})", "does not allow"),
    "query_host": ("http('https://evil.example?x=/allowed.example', {})", "does not allow"),
    "plain_http": ("http('http://allowed.example/', {})", "only https"),
    "file_url": ("http('file:///etc/passwd', {})", "only https"),
    "header_file": ("http('https://allowed.example/', { headers = { ['@/etc/passwd'] = '' } })", "bad header"),
    "header_line": ("http('https://allowed.example/', { headers = { a = 'b\\nhost: evil.example' } })", "bad header"),
    "program": ("mcp('/bin/sh', 'x', {})", "is not a program"),
    "files": ("io.open('/etc/passwd')", ""),
    "command": ("os.execute('true')", ""),
    "pattern": ("matches('(a+)+$', ('a'):rep(5000) .. 'b')", ""),
    "bad_answer": ("return 7", ""),
    "syntax": ("end end", ""),
}
bad = []


def check(what, ok, more=""):
    print("ok  " if ok else "FAIL", what, "" if ok else more)
    if not ok: bad.append(what)


def until(ready, patience=20):
    end = time.time() + patience
    while time.time() < end:
        if ready(): return True
        time.sleep(0.02)
    return False


class Home:
    def __init__(self, folder):
        self.home = Path(folder) / "tack"
        self.env = {"TACK_HOME": str(self.home), "PATH": f"{folder}:{os.environ['PATH']}"}
        (Path(folder) / "curl").write_text(CURL)
        (Path(folder) / "curl").chmod(0o755)
        (self.home / "sources").mkdir(parents=True)
        self.home.chmod(0o700)
        (self.home / "sources.json").write_text(json.dumps({"sites": {"allowed.example": {}}, "programs": {}, "settings": {}}))
        self.daemon = None

    def source(self, name, body): (self.home / "sources" / f"{name}.lua").write_text(f"function poll(input, cursor, now)\n{body}\nend\n")
    def tack(self, *argv): return run([BIN, *argv], env=self.env, capture_output=True, text=True, timeout=30)
    def watching(self): return self.tack("watching").stdout
    def events(self, name):
        file = self.home / "events.jsonl"
        said = [json.loads(x) for x in file.read_text().splitlines()] if file.exists() else []
        return [e["event"]["id"] for e in said if e["monitor"] == name]
    def saved(self): return json.loads((self.home / "monitors.json").read_text())

    def start(self):
        with open(self.home / "log", "a") as log: self.daemon = Popen([BIN, "serve"], env=self.env, stdout=DEVNULL, stderr=log)
    def up(self): return until(lambda: self.tack("watching").returncode == 0)
    def kill(self):
        self.daemon.send_signal(signal.SIGKILL)
        self.daemon.wait()

    def due_now(self):
        """With the daemon stopped, makes every monitor due."""
        saved = self.saved()
        for m in saved.values(): m["due"] = 0
        (self.home / "monitors.json").write_text(json.dumps(saved))


def side_by_side(h):
    for name in "abcd": h.source(f"slow_{name}", "local r = http('https://allowed.example/', {}) return { cursor = r.status, events = { { id = r.headers.location } } }")
    began = time.time()
    for name in "abcd": h.tack("watch", name, f"slow_{name}", "{}")
    done = until(lambda: all(h.events(n) for n in "abcd"))
    took = time.time() - began
    check(f"four sources of 1 s each finish side by side ({took:.1f} s)", done and took < 2.5, h.watching())
    check("a redirect is given to the source, not followed", h.events("a") == ["https://evil.example/"])
    check("the daemon answers while they poll", h.tack("watching").returncode == 0)
    for name in "abcd": h.tack("unwatch", name)


def hostile(h):
    for name, (body, _) in HOSTILE.items():
        h.source(name, body)
        h.tack("watch", name, name, "{}")
    settled = until(lambda: h.watching().count("failing:") == len(HOSTILE), 90)
    listed = {line.split(" ")[0]: line for line in h.watching().splitlines()}
    for name, (_, why) in HOSTILE.items(): check(f"hostile {name}", "failing:" in listed[name] and why in listed[name], listed[name])
    check("the daemon is still the same one", settled and h.daemon.poll() is None)
    for name in HOSTILE: h.tack("unwatch", name)
    check("a source outside the folder", h.tack("watch", "x", "../sources/slow_a", "{}").returncode == 1)
    check("an input that is no object", h.tack("watch", "x", "slow_a", "7").returncode == 1)
    check("polling too often", h.tack("watch", "x", "slow_a", "{}", "1").returncode == 1)


def limits(h):
    h.source("limited", "return { wait = 40 }")
    h.source("free", "return { cursor = 1, events = {} }")
    h.tack("watch", "one", "limited", "{}")
    until(lambda: "rate limited" in h.watching())
    h.tack("watch", "two", "limited", "{}")
    h.tack("watch", "three", "free", "{}")
    until(lambda: "three (free): every 60 s" in h.watching())
    time.sleep(1.5)
    check("a rate limit holds every monitor of that source and no other", h.saved()["two"]["due"] == 0 and h.saved()["three"]["cursor"] == 1, h.watching())
    for name in ("one", "two", "three"): h.tack("unwatch", name)


def failures(h):
    h.source("flaky", "if cursor then error('down') end return { cursor = { at = 1 }, events = {} }")
    h.tack("watch", "flaky", "flaky", "{}", "20")
    until(lambda: "every 20 s" in h.watching())
    for failures in (1, 2):
        h.kill(), h.due_now(), h.start(), h.up()
        until(lambda: h.saved()["flaky"]["failures"] == failures)
        m = h.saved()["flaky"]
        check(f"failure {failures} keeps the cursor and waits {20 << failures} s", m["cursor"] == {"at": 1} and abs(m["due"] - time.time() - (20 << failures)) < 5, m)
    h.source("flaky", "return { cursor = { at = 2 }, events = { { id = 'back' } } }")
    h.kill(), h.due_now(), h.start(), h.up()
    check("an edited source counts at the next poll", until(lambda: h.events("flaky") == ["back"]))
    h.tack("unwatch", "flaky")
    check("nothing is left after unwatch", "flaky" not in h.watching())


def crashes(h, rounds=400):
    h.source("count", "local n = (cursor or 0) + 1 return { cursor = n, events = { { id = n } } }")
    h.tack("watch", "count", "count", "{}")
    until(lambda: h.events("count"))
    random.seed(4)
    for _ in range(rounds):
        h.kill(), h.due_now(), h.start()
        time.sleep(random.uniform(0.0, 0.03))
    h.up()
    until(lambda: h.saved()["count"]["due"] > 0)
    time.sleep(0.5)
    got, cursor = h.events("count"), h.saved()["count"]["cursor"]
    lost = set(range(1, int(cursor) + 1)) - {int(x) for x in got}
    check(f"{rounds} kills: {int(cursor)} polls, {len(got) - len(set(got))} repeated, {len(lost)} lost", cursor > rounds / 4 and not lost, lost)
    h.kill()
    saved = h.saved()
    saved["count"].update(pending=[{"id": "waiting"}], due=int(time.time()) + 600)
    (h.home / "monitors.json").write_text(json.dumps(saved))
    h.start(), h.up()
    check("events a crash left behind are written at the next start", h.events("count")[-1] == "waiting" and h.saved()["count"]["pending"] == [])


with tempfile.TemporaryDirectory() as tmp:
    h = Home(tmp)
    h.start()
    try:
        check("the daemon starts", h.up())
        for part in (side_by_side, hostile, limits, failures, crashes): part(h)
    finally: h.kill()
print("all pass" if not bad else f"{len(bad)} failed")
sys.exit(bool(bad))
