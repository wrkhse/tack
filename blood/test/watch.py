"""Sources in the real daemon, against a web server of our own: hostile, rate limited, failing, woken, finished and killed.

    python3 test/watch.py <folder from build.sh> [part ...]
"""
import hashlib, hmac, http.client, http.server, json, os, random, re, shutil, signal, sqlite3, sys, tempfile, threading, time
from pathlib import Path
from subprocess import run

OUT = Path(sys.argv[1]).resolve()
HOSTILE = {
    "loop": ("while true do end", "maximum execution steps"),
    "memory": ("local s = 'x' while true do s = s .. s end", ""),
    "recursion": ("local function f() return 1 + f() end return f()", ""),
    "other_host": ("http('https://evil.example/', {})", "requests to evil.example are not allowed"),
    "suffix_host": ("http('https://allowed.example.evil.example/', {})", "are not allowed"),
    "user_host": ("http('https://allowed.example@evil.example/', {})", "are not allowed"),
    "backslash_host": ("http('https://allowed.example\\\\@evil.example/', {})", "are not allowed"),
    "query_host": ("http('https://evil.example?x=/allowed.example', {})", "are not allowed"),
    "wildcard_host": ("http('https://1249763844?x.wild.example/', {})", "are not allowed"),
    "plain_http": ("http('http://allowed.example/', {})", "only https"),
    "file_url": ("http('file:///etc/passwd', {})", "only https"),
    "header_file": ("http('https://allowed.example/', { headers = { ['@/etc/passwd'] = '' } })", "bad header"),
    "header_line": ("http('https://allowed.example/', { headers = { a = 'b\\nhost: evil.example' } })", "bad header"),
    "program": ("mcp('/bin/sh', 'x', {})", "is not a program"),
    "files": ("io.open('/etc/passwd')", ""),
    "command": ("os.execute('true')", ""),
    "pattern": ("matches('(a+)+$', ('a'):rep(5000) .. 'b')", ""),
    "bad_answer": ("return 7", ""),
}


class Site(http.server.ThreadingHTTPServer):
    """Answers /PATH with what `answers` holds for it, and counts the requests."""
    def __init__(self):
        self.answers, self.asked = {}, []
        super().__init__(("127.0.0.1", 0), Page)
        self.at = f"127.0.0.1:{self.server_port}"
        threading.Thread(target=self.serve_forever, daemon=True).start()


class Page(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_GET(self):
        self.server.asked.append((self.path, self.headers.get("authorization")))
        status, headers, body = self.server.answers.get(self.path, (200, {}, "{}"))
        self.send_response(status)
        for k, v in headers.items(): self.send_header(k, v)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body.encode())


class Home:
    def __init__(self, tmp):
        self.site = Site()
        self.dir = Path(tmp).resolve()
        self.program = self.dir / "sourcefed"
        shutil.copy(OUT / "sourcefed", self.program)
        self.env = {"HOME": str(self.dir), "XDG_CONFIG_HOME": str(self.dir / "config"), "TACK_HOME": str(self.dir / "home"), "PATH": os.environ["PATH"]}
        self.sources = self.dir / "config/sourcefed/sources"
        for f in self.sources, self.dir / "home/access", self.dir / "home/tokens": f.mkdir(parents=True)
        (self.dir / "home/tokens/site").write_text("a-token\n")
        (self.dir / "home/access/sourcefed.json").write_text(json.dumps({"sites": {self.site.at: {"token": "site"}, "allowed.example": {}, "*.wild.example": {"token": "site"}}, "programs": {}, "settings": {"site": f"http://{self.site.at}"}}))

    def source(self, name, body): (self.sources / f"{name}.lua").write_text(f"function poll(input, cursor, now)\n{body}\nend\n")
    def raw(self, *args): return run([self.program, *args], env=self.env, cwd=self.dir, capture_output=True, text=True, timeout=60)
    def __call__(self, *args):
        got = self.raw(*args)
        assert got.returncode == 0, (args, got.stderr)
        return got.stdout.strip()

    def until(self, want, *args, seconds=15):
        end = time.time() + seconds
        while True:
            said = self(*args)
            if want(said): return said
            assert time.time() < end, f"{args} still says: {said[-600:]}"
            time.sleep(0.1)

    def kill(self, what):
        killed = 0
        for pid in run(["pgrep", "-f", f"^{re.escape(str(self.program))} {what}"], capture_output=True, text=True).stdout.split():
            try: os.kill(int(pid), signal.SIGKILL); killed += 1
            except ProcessLookupError: pass
        return killed

    def __enter__(self): return self
    def __exit__(self, *_):
        while self.kill(""): time.sleep(0.1)


def hostile(h):
    for name, (body, _) in HOSTILE.items():
        h.source(name, body)
        h.raw("watch", "--name", name, "--source", name)
    said = h.until(lambda s: len([l for l in s.splitlines() if "): " in l]) == len(HOSTILE), "watching", seconds=120)
    for line in said.splitlines(): assert HOSTILE[line.split(" ")[0]][1] in line, line
    assert not h.site.asked
    h.source("syntax", "end end")
    for kind, why in ("../sources/loop", "names have no /"), ("syntax", "syntax.lua: "):
        got = h.raw("watch", "--name", "x", "--source", kind)
        assert got.returncode == 1 and why in got.stderr, got
    print(f"ok {len(HOSTILE)} hostile sources each fail with their reason, and reach nothing")


def polls(h):
    at = f"http://{h.site.at}"
    h.site.answers["/moved"] = (302, {"location": "https://evil.example/"}, "")
    h.source("moved", "local r = http(settings.site .. '/moved', {}) return { cursor = 1, events = { { id = r.headers.location, summary = r.status } } }")
    h("watch", "--name", "moved", "--source", "moved")
    h.until(lambda s: 'moved "https://evil.example/": 302' in s, "events")
    assert h.site.asked == [("/moved", "Bearer a-token")] and "a-token" not in h("events")
    print("ok a request carries the token, which the source never sees, and a redirect is handed to it")

    h.source("limited", "local r = http(settings.site .. '/' .. input.at, {}) if r.status == 429 then return { wait = tonumber(r.headers['retry-after']) } end return { cursor = 1, events = { { id = 'done' } } }")
    h.site.answers["/a"] = (429, {"retry-after": "6"}, "")
    h("watch", "--name", "a", "--source", "limited", "--input", '{"at":"a"}')
    h.until(lambda s: "a (limited): rate limited" in s, "watching")
    h.site.answers["/a"] = (200, {}, "")
    began = time.time()
    h("watch", "--name", "b", "--source", "limited", "--input", '{"at":"b"}')
    h("send", "--name", "b", "--line", "now")
    h.until(lambda s: "b (limited): rate limited" in s, "watching")
    assert "/b" not in [p for p, _ in h.site.asked]
    h.until(lambda s: 'a "done"' in s and 'b "done"' in s, "events")
    assert 3 < time.time() - began < 11, time.time() - began
    print("ok a rate limit holds every watch of that source, also one that is woken, and ends by itself")

    h.source("count", "local n = (cursor or 0) + 1 return { cursor = n, events = { { id = 'same', summary = n } } }")
    h("watch", "--name", "c", "--source", "count")
    h.until(lambda s: 'c "same": 1' in s, "events")
    began = time.time()
    h("send", "--name", "c", "--line", "x")
    h.until(lambda s: 'c "same": 2' in s, "events", seconds=5)
    took = time.time() - began
    time.sleep(2)
    assert 'c "same": 3' not in h("events")
    print(f"ok a line wakes a source at once ({took:.1f} s) and once; an event with the same id counts at each poll")

    h.source("count", "if cursor == 2 then error('down', 0) end local n = (cursor or 0) + 10 return { cursor = n, events = { { id = 'same', summary = n } } }")
    h.until(lambda s: "c (count): " in s and "down" in s, "watching")
    h.source("count", "local n = (cursor or 0) + 100 return { cursor = n, events = { { id = 'same', summary = n } }, done = n > 101 }")
    h.until(lambda s: 'c "same": 102' in s, "events")
    h.until(lambda s: "c (count)" not in s, "watching")
    h("watch", "--name", "c", "--source", "count")
    h.until(lambda s: 'c "same": 202' in s, "events")
    h("watch", "--name", "c", "--source", "count", "--input", '{"every":20}')
    h.until(lambda s: 'c "same": 100' in s, "events")
    print("ok a failure keeps the cursor, a finished watch ends, and only the same input goes on from the same place")


def fields(h):
    for given, want in ('{"repo":"a/b"}', "it needs prNumber (number)"), ('{"repo":"a/b","prNumber":"7"}', "it needs prNumber (number)"), ('{"repo":"a/b","prNumbr":7}', "it has no field prNumbr"), ('[]', "must be a JSON object"), ("{", "not JSON"):
        got = h.raw("watch", "--name", "x", "--source", "github", "--input", given)
        assert got.returncode == 1 and want in got.stderr, (given, got.stderr)
    assert h("watching") == "nothing is watched"
    assert "prNumber (number), repo (text)" in h("sources")
    (h.sources / "github.lua").write_text("-- Mine.\nfields = { x = 'text' }")
    said = h("sources")
    assert "github: Mine.\n  x (text)" in said and "One pull request" not in said
    print("ok a wrong input is refused with what the source takes; the nearest source is the one listed")


def webhooks(h):
    """The deliveries recorded from today's Sourcefed; Slack's are signed again, since theirs are too old by now."""
    port = random.randrange(20000, 60000)
    secrets = json.loads((Path(__file__).parent / "webhooks.json").read_text())
    for kind, form in secrets.items():
        (h.dir / f"home/tokens/{kind}-webhook").write_text(form["secret"] + "\n")
        # The same input as the real source, without its requests.
        real = (Path(__file__).resolve().parent.parent / f"sourcefed/sources/{kind}.lua").read_text()
        (h.sources / f"{kind}.lua").write_text(re.sub(r"\nfunction poll\(.*?end\n", "\n", real, flags=re.S) + "\nfunction poll(input, cursor, now) local n = (cursor or 0) + 1 return { cursor = n, events = { { id = 'p', summary = n } } } end\n")
    inputs = {"seven": ("github", {"repo": "Example-Org/example-repo", "prNumber": 7}), "eight": ("github", {"repo": "example-org/example-repo", "prNumber": 8}),
              "thread": ("slack", {"channelId": "C123", "threadTs": "1700000000.000100"}), "dm": ("slack", {"channelId": "D999"}), "other": ("slack", {"channelId": "C124", "threadTs": "1"})}
    for name, (kind, given) in inputs.items(): h("watch", "--name", name, "--source", kind, "--input", json.dumps(given))
    h.until(lambda s: len(s.splitlines()) == 5, "events")
    h("webhooks", "--port", str(port))

    def post(path, body, headers, method="POST"):
        end = time.time() + 10
        while True:
            try:
                c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
                c.request(method, path, body, headers)
                got = c.getresponse()
                return got.status, got.read().decode()
            except ConnectionRefusedError:
                assert time.time() < end, h("watching")
                time.sleep(0.1)

    polls = dict.fromkeys(inputs, 1)
    for kind, form in secrets.items():
        for case in form["cases"]:
            headers, body = dict(case["headers"]), case["body"]
            if kind == "slack":
                old = headers["x-slack-request-timestamp"]
                sign = lambda at: "v0=" + hmac.new(form["secret"].encode(), f"v0:{at}:{body}".encode(), hashlib.sha256).hexdigest()
                assert headers["x-slack-signature"] == sign(old), "signed as Slack does"
                at = str(int(time.time()) - (540 if case["name"] == "stale" else 0))
                headers.update({"x-slack-request-timestamp": at, "x-slack-signature": sign(at)})
            status, said = post("/" + kind, body, headers)
            assert status == case["status"] and case.get("said", "") in said, (case["name"], status, said)
            for name in case.get("wakes", []):
                polls[name] += 1
                h.until(lambda s: f'{name} "p": {polls[name]}' in s, "events", seconds=5)
    time.sleep(2)
    got = h("events").splitlines()
    assert {n: sum(l.startswith(n + " ") for l in got) for n in inputs} == polls, got
    print("ok the 8 recorded webhooks are accepted or refused as today, and wake only the watches they are about")

    at = str(int(time.time()))
    body = json.dumps({"type": "event_callback", "event": {"type": "message", "channel": "C123", "ts": "1700000400.000500", "text": "not in the thread"}})
    sign = "v0=" + hmac.new(secrets["slack"]["secret"].encode(), f"v0:{at}:{body}".encode(), hashlib.sha256).hexdigest()
    assert post("/slack", body, {"x-slack-request-timestamp": at, "x-slack-signature": sign}) == (202, "0 woken")
    review = next(c for c in secrets["github"]["cases"] if c["name"] == "review")
    for path, body, headers, method, want in (("/github", review["body"] + " ", review["headers"], "POST", 401), ("/nothing", "{}", {}, "POST", 404), ("/..%2Fgithub", "{}", {}, "POST", 400),
                                              ("/lines", "{}", {}, "POST", 404), ("/github", b"\xff\xfe", {}, "POST", 400), ("/github", "x" * 1_100_000, {}, "POST", 413), ("/github", None, {}, "GET", 405)):
        got = post(path, body, headers, method)
        assert got[0] == want, (path, method, got)
    (h.dir / "home/tokens/github-webhook").unlink()
    empty = {"x-hub-signature-256": "sha256=" + hmac.new(b"", review["body"].encode(), hashlib.sha256).hexdigest()}
    assert post("/github", review["body"], empty)[0] == 401, "no secret, no entry"
    h.kill("daemon")
    assert "webhooks (webhooks)" in h("watching") and post("/github", "{}", {})[0] == 401
    h("unwatch", "--name", "webhooks")
    time.sleep(1.5)
    try: post("/github", "{}", {}); raise SystemExit("still listening")
    except AssertionError: pass
    print("ok changed, unknown, broken and too large deliveries are refused; listening ends with unwatch")


def kills(h):
    h.source("tick", "every = 15 local n = (cursor or 0) + 1 return { cursor = n, events = { { id = 'e', summary = n } } }")
    for n in "a", "b": h("watch", "--name", n, "--source", "tick")
    killed = 0
    while killed < 400:
        for n in "a", "b": h("send", "--name", n, "--line", "x")
        time.sleep(random.uniform(0.02, 0.15))
        killed += h.kill("work" if random.random() < 0.3 else "daemon")
    time.sleep(6)
    db = sqlite3.connect(h.dir / "home/daemon.db")
    told = 0
    for n in "a", "b":
        got = [json.loads(d)["summary"] for d, in db.execute("select data from events where key = ? order by id", (f"sourcefed/{n}",))]
        cursor = json.loads(db.execute("select state from works where key = ?", (f"sourcefed/{n}",)).fetchone()[0])["cursor"]
        assert got == list(range(1, len(got) + 1)) and got[-1] == cursor and len(got) > 5, (got[-5:], cursor)
        told += len(got)
    print(f"ok {killed} kills while polling: {told} polls, each told once, in order")


for part in sys.argv[2:] or ["hostile", "polls", "fields", "webhooks", "kills"]:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, Home(tmp) as h: globals()[part](h)
