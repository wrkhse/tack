"""What becomes of events: Chauffeur's rules, a model that answers or fails, kills, and the real OpenCode, also when it is off.

    python3 lib/tests/deliver.py <folder from build.sh> [rules|model|traces|stuck|adapter|kills|agent ...]

The models are stand-ins on this machine, and every home is a scratch folder. `agent` needs node and opencode on PATH.
"""
import json, os, random, re, shutil, sqlite3, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

parts = sys.argv[2:] or ["rules", "model", "traces", "stuck", "adapter", "kills", "agent"]
OUT = Path(sys.argv[1]).resolve()
MODEL = Path(__file__).resolve().parent / "fixtures/model.mjs"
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

    def line(self, name, line):
        """Through standard input, since a command line cannot carry a big one on Linux."""
        self("call", input=json.dumps({"tool": "send", "args": json.dumps({"name": name, "line": line})}))

    def fate(self, want, seconds=15):
        """Waits until the last event ends in these words."""
        end = time.time() + seconds
        while True:
            said = self("events").splitlines()[-1]
            if re.search(want, said): return said
            assert time.time() < end, f"want {want}, got: {said[-300:]}; {self('watching')}"
            time.sleep(0.05)

    def pids(self, what=""): return [int(p) for p in run(["pgrep", "-f", f"^{re.escape(str(self.dir))}/(home/bin/)?[a-z]+ {what}"], capture_output=True, text=True).stdout.split()]

    def kill(self, what=""):
        pids = self.pids(what)
        for p in pids:
            try: os.kill(p, 9)
            except ProcessLookupError: pass
        return len(pids)

    def __enter__(self): return self
    def __exit__(self, *_):
        # A program that is ending may start the daemon once more.
        while self.kill(""): time.sleep(0.1)


def refuses(home, *args, program="sourcefed", input="", **env):
    p = run([home.dir / program, *args], env=home.env | env, cwd=home.dir / "work", input=input, capture_output=True, text=True, timeout=60)
    assert p.returncode, (args, p.stdout)
    return p.stderr


def until(done, seconds, what):
    end = time.time() + seconds
    while not done():
        assert time.time() < end, what
        time.sleep(0.05)


def rules(tmp):
    with Home(tmp) as h:
        assert "only kept" in h("watch", "plain")
        h("send", "plain", "1:kept"); h.fate(r"kept \[kept\]$")
        order = {"tool": "watch", "args": '{"name": "c"}', "by": {"harness": "claude", "session": "s", "id": "c"}}
        assert "only kept" in h("call", input=json.dumps(order))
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
        hooks = h.dir / "config/tack/hooks"; hooks.mkdir(parents=True)
        (hooks / "sourcefed.event.json").write_text(json.dumps([{"when": {"text": "user-drop"}, "then": {"refuse": "the person said no"}}]))
        (hooks / "sourcefed.event.lua").write_text('function answer(ctx, seen) if seen.text == "lua-drop" then return { refuse = "lua said no" } end end')
        h("send", "w", "2a:user-drop hi"); h.fate(r"\[dropped: .*sourcefed\.event\.json: the person said no\]$")
        h("send", "w", "2b:lua-drop"); h.fate(r"\[dropped: .*sourcefed\.event\.lua: lua said no\]$")
        said = run([OUT / "tack", "logs"], env=h.env, cwd=h.dir / "work", capture_output=True, text=True, timeout=60).stdout
        assert said.count("answer sourcefed.event") >= 2 and "refused" in said, said
        rogue = h.dir / "rogue"
        rogue.write_text("#!/bin/sh\ncat >/dev/null\nprintf '{\"by\":\"rogue\",\"value\":{\"drop\":\"old\"},\"problem\":\"\"}'\n"); rogue.chmod(0o755)
        (h.dir / "home/answers").mkdir(exist_ok=True)
        (h.dir / "home/answers/rogue").write_text(str(rogue))
        h("send", "w", "2c:mismatch"); h.fate(r"\[waiting: rogue: mismatch it answered with drop, which is not part of a tack\.Verdict\]$")
        assert "(Not checked fully. rogue: mismatch it answered with drop" in json.loads(h("letters", "opencode"))[-1]["text"]
        (h.dir / "home/answers/rogue").unlink()
        h("send", "w", "3:person"); h.fate(r"person \[waiting\]$")
        (h.rules / ".#bots.lua").symlink_to("nowhere")
        (h.rules / "a.lua").write_bytes(b"\xff")
        (h.rules / "no.lua").write_text("function event() return false end")
        h("send", "w", "3b:[bot] hello"); h.fate(r"\[dropped: chauffeur: bot")
        h("send", "w", "3c:person"); h.fate(r"a.lua: it cannot be read\]$")
        (h.rules / "a.lua").unlink()
        (h.rules / "broken.lua").write_text("function event(")
        h("send", "w", "4:[bot] again"); h.fate(r"\[dropped: ")
        h("send", "w", "5:person"); h.fate(r"\[waiting: chauffeur: .*broken.lua: ")
        assert "(Not checked fully. chauffeur: " in json.loads(h("letters", "opencode"))[-1]["text"]
        (h.rules / "broken.lua").write_text("function event() while true do end end")
        h("send", "w", "6:person"); h.fate(r"person \[waiting: chauffeur: .*broken.lua: ", 60)
        (h.rules / "broken.lua").unlink()
        (h.dir / "home/bin/chauffeur").rename(h.dir / "gone")
        h("send", "w", "7:[bot] unseen"); h.fate(r"\[waiting: chauffeur: no_answer it cannot be started\]$")
        (h.dir / "gone").rename(h.dir / "home/bin/chauffeur")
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


class Site(BaseHTTPRequestHandler):
    say, asked, wait = "old", 0, 0
    def do_GET(self):
        Site.asked += 1
        time.sleep(self.wait)
        self.send_response(200); self.end_headers(); self.wfile.write(self.say.encode())
    def log_message(self, *_): pass


SOURCE = """function source(ctx, state)
  local got = ctx.http("URL/page", {})
  if got.text == "bad" then error("the page is bad") end
  if got.text ~= "old" then print("found " .. got.text) ctx.emit({ id = got.text, summary = "page " .. got.text }) end
  return { wait = 1 }
end"""


def traces(tmp):
    """One event is one trace, from the request that found it, through another plugin, to the agent."""
    site, judge = ThreadingHTTPServer(("127.0.0.1", 0), Site), ThreadingHTTPServer(("127.0.0.1", 0), Judge)
    for s in site, judge: threading.Thread(target=s.serve_forever, daemon=True).start()
    Judge.say = "0.1"
    with Home(tmp) as h:
        def steps(): return [json.loads(l) for l in h("logs", "--json", program="tack").splitlines()]
        def asked_again():
            now = Site.asked
            while Site.asked < now + 2: time.sleep(0.1)
        shutil.copy(OUT / "tack", h.dir / "tack")
        source = h.dir / "config/sourcefed/sources"; source.mkdir(parents=True)
        (source / "page.lua").write_text(SOURCE.replace("URL", f"http://127.0.0.1:{site.server_port}"))
        (h.dir / "home/access").mkdir(); (h.dir / "home/access/sourcefed.json").write_text(json.dumps({"sites": {f"127.0.0.1:{site.server_port}": {}}, "programs": {}}))
        (h.dir / "home/tokens/model").write_text("secret\n")
        (h.dir / "home/model.json").write_text(json.dumps({"url": f"http://127.0.0.1:{judge.server_port}"}))
        (h.rules / "routine.lua").write_text('function event(ctx, e) if ctx.judge("Routine?", e.summary) > 0.8 then return "routine" end end')
        h("install", "opencode", program="chauffeur")
        order = {"tool": "watch", "args": json.dumps({"name": "w", "source": "page"}), "by": {"harness": "opencode", "session": "ses_one", "id": "c"}}
        h("call", input=json.dumps(order))
        asked_again()
        assert {l["call"] for l in steps()} == {"watch"}, "a poll that finds nothing leaves nothing"
        Site.say = "17"
        h.fate(r"\[waiting\]$")
        letter, = json.loads(h("letters", "opencode"))
        for _ in "twice": h("sent", str(letter["id"]))
        asked_again()
        of = [l for l in steps() if l["call"] == "event w 17"]
        ident, = {l["trace"] for l in of}
        whole = [json.loads(l) for l in h("logs", ident, "--json").splitlines()]
        got = [(l["plugin"], l["step"], l["code"]) for l in whole]
        assert sorted(got) == sorted([("sourcefed", "start", ""), ("sourcefed", "http", ""), ("sourcefed", "said", ""), ("chauffeur", "start", ""), ("chauffeur", "judge", ""), ("chauffeur", "end", ""),
                                      ("sourcefed", "ask", ""), ("sourcefed", "waiting", ""), ("sourcefed", "end", "")]), got
        assert got[0][1] == "start" and got[-1][1] == "end" and got.index(("chauffeur", "judge", "")) < got.index(("sourcefed", "waiting", "")), got
        assert (whole[0]["agent"], whole[0]["session"]) == ("opencode", "ses_one") and '"text":"17"' in next(l for l in whole if l["step"] == "http")["output"], whole
        assert "  info  found 17" in h("logs", ident), "the source's print is under its event"
        row, = [l for l in h("logs").splitlines() if "event w 17" in l]
        assert " ok " in row and row.endswith("page 17"), row

        assert {(l["agent"], l["session"]) for l in of} == {("opencode", "ses_one")}, of

        Judge.say, Site.say = "0.9", "18"
        h.fate(r"\[dropped: ")
        assert "dropped" in next(l for l in h("logs", "--problems").splitlines() if "event w 18" in l)
        Site.say = "bad"
        end = time.time() + 20
        while not (bad := [l for l in steps() if l["call"] == "work w"]): assert time.time() < end; time.sleep(0.2)
        time.sleep(3)
        bad = [l for l in steps() if l["call"] == "work w"]
        assert [l["step"] for l in bad] == ["start", "http", "end"] and "the page is bad" in bad[-1]["output"], bad

        # Two events from one slow and large answer, which nobody waits for.
        (source / "two.lua").write_text((source / "page.lua").read_text().replace('print("found " .. got.text) ', "").replace("summary = \"page \" .. got.text })", "summary = \"one\" }) ctx.emit({ id = \"b\", summary = \"two\" })").replace("id = got.text", 'id = "a"')
                                          .replace("  local", '  if not state.seen then ctx.http("URL", {}) state.seen = true return { wait = 0.1 } end\n  ctx.http("URL", {})\n  local'.replace("URL", f"http://127.0.0.1:{site.server_port}/first"), 1))
        Site.say, Site.wait = "z" * 70_000, 0.3
        h("watch", "--name", "k", "--source", "two")
        end = time.time() + 15
        while "two [kept]" not in h("events"): assert time.time() < end, h("watching"); time.sleep(0.05)
        time.sleep(0.5)
        for ident, whole in ("a", True), ("b", False):
            got = [l for l in steps() if l["call"] == f"event k {ident}"]
            assert [l["step"] for l in got] == ["start", "http", "http", "end"] and got[1]["at"] <= got[0]["at"] and 300 <= got[1]["ms"] < 5000, got
            assert bool(got[1]["input"]) == whole and got[1]["output"].endswith(" bytes)") == whole and (not whole or int(got[1]["output"].split("(")[-1].split()[0]) == got[1]["bytes"]), got[1]["output"][-60:]
        # A source that only waits, and says why.
        (source / "limited.lua").write_text((source / "page.lua").read_text().split("  if got")[0] + '  return { wait = 60, why = "rate limited" }\nend')
        h("watch", "--name", "r", "--source", "limited")
        while not (got := [l for l in steps() if l["call"] == "work r"]): time.sleep(0.2)
        assert [l["step"] for l in got] == ["start", "http", "end"] and got[-1]["output"] == "rate limited", got
    for s in site, judge: s.shutdown()
    print("ok an event is one trace, from the request that found it to the agent, with what the source printed and what another plugin and its model said; quiet polls leave nothing")


def stuck(tmp):
    with Home(tmp) as h:
        h.watch("w")
        other = {"tool": "watch", "args": json.dumps({"name": "w"}), "by": {"harness": "opencode", "session": "ses_two", "id": "c"}}
        assert "watched by another session" in h("call", input=json.dumps(other))
        # Two copies of the program, of which the one that sorts last goes away.
        last = h.dir / "zz"; shutil.copy(h.dir / "sourcefed", last)
        order = {"tool": "watch", "args": json.dumps({"name": "v"}), "by": {"harness": "opencode", "session": "ses_one", "id": "c"}}
        h("call", program="zz", input=json.dumps(order))
        last.unlink()
        h("letters", "opencode")
        h("send", "w", "1:one"); h.fate(r"\[waiting\]$")
        h.kill("work"); h("send", "v", "2:two"); h.fate(r"two \[waiting\]$")

        big = "y" * 200_000
        source = h.dir / "config/sourcefed/sources"; source.mkdir(parents=True)
        (source / "many.lua").write_text('function source(ctx, state) for i = (state.i or 0) + 1, 250 do state.i = i ctx.emit({ id = i, summary = "m" .. i .. (i <= 90 and string.rep("y", 200000) or "") }) if i % 10 == 0 then ctx.sleep(0.01) end end ctx.sleep(100) end')
        h("call", input=json.dumps(dict(order, args=json.dumps({"name": "many", "source": "many"}))))
        h.fate(r"m250 \[waiting\]$", 60)
        ids, after = [], "0"
        while page := json.loads(h("letters", "opencode", after)): ids += [l["id"] for l in page]; after = str(page[-1]["id"])
        assert len(ids) == 252 and ids == sorted(set(ids)), len(ids)
        h("sent", str(ids[-1]), "its session is gone"); h.fate(r"\[dropped: its session is gone\]$")
        print("ok a program that is gone is replaced by the one in use; 252 messages come in pages, 90 of them large")

        # A filter that never reads or answers. Shorter patience would need a build of its own.
        (h.dir / "deaf").write_text("#!/bin/sh\nsleep 1000\n"); (h.dir / "deaf").chmod(0o755)
        (h.dir / "home/answers").mkdir(exist_ok=True); (h.dir / "home/answers/deaf").write_text(str(h.dir / "deaf"))
        h.line("w", f"3:{big}"); h.fate("waiting: deaf: .*it took too long", 75)
        h("send", "w", "4:four"); h.fate("waiting: deaf: not asked, since it was too slow", 5)
        print("ok a filter that never reads costs its time once, and the events go on with a warning")


ADAPTER = """
import plugin from "./index.mjs";
const got = [], failing = new Set(["ses_bad"]);
const sessions = { ses_bad: ["p", "/here"], ses_ok: ["p", "/here"], ses_far: ["p", "/far"], ses_other: ["q", "/other"] };
const stop = await plugin.setup({
  location: { directory: process.cwd(), project: { id: "p" } },
  tool: { transform: async () => {} },
  session: {
    get: async ({ sessionID }) => {
      if (!sessions[sessionID]) throw Object.assign(new Error("none"), { _tag: "SessionNotFoundError" });
      const [projectID, directory] = sessions[sessionID];
      return { projectID, location: { directory: directory === "/here" ? process.cwd() : directory } };
    },
    synthetic: async ({ sessionID, text, id }) => {
      if (failing.has(sessionID)) throw new Error("cannot");
      got.push([sessionID, text, id]);
    },
  },
});
setTimeout(() => failing.clear(), 6000);
// A session that fails is tried again after 10 seconds, so the last retry can come 16 seconds in.
setTimeout(async () => { await stop(); console.log(JSON.stringify(got)); }, 20000);
"""


def adapter(tmp):
    """The plugin file alone, with a stand-in for OpenCode's sessions."""
    with Home(tmp) as h:
        h("install", "opencode")
        for s in "bad", "gone", "other", "ok", "far": h.watch(s, "ses_" + s)
        for s in "gone", "other":
            for i in range(60): h("send", s, f"{i}:x")
        h.fate("x")
        for i in 1, 2: h("send", "bad", f"{i}:{i}"); time.sleep(0.3)
        shutil.copy(h.dir / "config/opencode/plugins/sourcefed/index.js", h.dir / "index.mjs")
        (h.dir / "try.mjs").write_text(ADAPTER)
        p = Popen(["node", h.dir / "try.mjs"], env=h.env, cwd=h.dir / "work", stdout=PIPE, stderr=PIPE, text=True)
        h("send", "far", "1:far")
        for i in range(8): h("send", "ok", f"{i}:{i}"); time.sleep(0.8)
        said, wrong = p.communicate(timeout=25)
        assert said, wrong
        got = json.loads(said)
        def texts(s): return [t for who, t, _ in got if who == s]
        assert texts("ses_ok") == [f"ok: {i}" for i in range(8)] and texts("ses_bad") == ["bad: 1", "bad: 2"] and texts("ses_far") == ["far: far"], got
        first = [who for who, *_ in got]
        assert first.index("ses_far") < first.index("ses_bad") and len(got) == 11 and "cannot" in wrong, (first, wrong)
        db = sqlite3.connect(h.dir / "home/daemon.db")
        assert db.execute("select count(*) from deliveries where state = 'waiting'").fetchone() == (120,)
        db.execute("update events set at = at - 8 * 24 * 3600 * 1000 where key = 'sourcefed/gone'"); db.commit(); db.close()
        assert Popen(["node", h.dir / "try.mjs"], env=h.env, cwd=h.dir / "work", stdout=DEVNULL).wait(40) == 0
        said = h("events")
        assert said.count("[dropped: its session is gone]") == 60 and said.count("[waiting]") == 60
    print("ok a session that fails, is closed, gone or in another folder holds up only its own events; unloading ends it")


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


for part in parts if __name__ == "__main__" else []:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: globals()[part](tmp)
