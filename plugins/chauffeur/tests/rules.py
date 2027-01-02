"""Chauffeur's rules for tool calls give the verdicts they should; and the ways rules can go wrong.

    python3 plugins/chauffeur/tests/rules.py <folder from build.sh> [recorded.jsonl]

The cases are those of Chauffeur's own capabilities/rules/tests/shipped_code.rs. A recorded file has one
call per line, { tool, workspace, input, fired }, with the rules that Chauffeur itself fired on it; they are replayed with
`chauffeur replay`.
"""
import http.server, json, os, pty, shutil, socket, sys, tempfile, threading, time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from subprocess import run

RECORDED = sys.argv.pop(2) if len(sys.argv) > 2 else None
BIN = str(Path(sys.argv[1]).resolve() / "chauffeur")
WORK = "/work/app"
# A few words of what each rule says.
SAYS = {
    "cat-to-read": "with the read tool", "grep-recursive": "with the grep tool", "hand-rolled-patch": "Change files with",
    "conventional-commits": "Conventional Commits", "prefer-cf-over-wrangler": "over Wrangler", "github-via-browser": "Use gh ",
    "jira-via-browser": "Use the jira", "slack-via-browser": "Use slackcli", "twitter-via-browser": "Use twitter-cli",
}
FIRE = {
    "conventional-commits": [
        'git add -A && git commit -m "fix bluf escaping"', "git commit -am 'wip stuff'", 'git --git-dir /x commit -m "update stuff"',
        'git --git-dir=/x commit -m "update stuff"', 'git --work-tree w commit -m "update stuff"', 'git --namespace n commit -m "update stuff"',
        ("execute", {"code": 'await sh("git commit -m \\"update stuff\\"")'})],
    "github-via-browser": ["curl -s https://api.github.com/repos/a/b/pulls/899"],
    "slack-via-browser": ["curl -s -X POST https://slack.com/api/chat.postMessage -d text=hi"],
    "twitter-via-browser": ["curl https://x.com/home"],
    "jira-via-browser": ["curl https://acme.atlassian.net/rest/api/2/issue/X-1", ("webfetch", {"url": "https://acme.atlassian.net/browse/X-1"})],
    "prefer-cf-over-wrangler": ["wrangler deploy", "npx -y wrangler d1 list", "pnpm dlx wrangler kv namespace list"],
    "grep-recursive": [
        "grep -rn parse .", "rg -n 'fn main' src", "rg TODO", "git grep -n parse", "timeout 30 nice -n 5 rg -n parse src",
        'echo "$(grep -rn parse src)"', "grep -n parse src/lib.rs"],
    "cat-to-read": [
        "cat src/cards/bluf.ts", "sed -n 1,80p src/cards/bluf.ts", "head -40 docs/guide.md | cut -c1-80", "cat /work/app/bench/ask/ranking.json",
        "cat src/a.rs 2>/dev/null", "cat src/a.rs 2>&1", "cat src/a.rs >&2"],
    "hand-rolled-patch": [
        "sed -i '' 's/a/b/' src/lib.rs", "perl -pi -e 's/a/b/' Cargo.toml", "echo x >> .gitignore", "cat > src/new.rs <<'EOF'\nfn main() {}\nEOF",
        "echo x >& src/lib.rs", "echo x >> CHANGELOG.md", "echo x > src/login.ts", "echo x > src/dialog.tsx", "echo x > catalog.json",
        "echo x > src/results.rs", "echo x > output.rs", "echo x > src/log/mod.rs", "echo x > src/output/writer.rs",
        "echo x > /work/app/src/results/a.rs", "perl -0pi -e 's/a/b/' src/lib.rs", "sed -Ei s/a/b/ src/lib.rs"],
}
SILENT = {
    "conventional-commits": [
        'git commit -m "feat(rules): decide in code" -m "body"', "git commit --message='chore!: drop node 18'", 'git -C repo commit -q --no-verify -m "fix: x"',
        'git --git-dir /x --work-tree w commit -m "fix: x"', "git commit -m \"$(cat <<'EOF'\nfeat: x\n\nbody\nEOF\n)\"",
        "git commit -m \"$(cat <<'EOF'\nupdate stuff\nEOF\n)\"", 'git commit -m "$MSG"', 'git commit --message="$MSG"', 'git commit -am "$(date)"',
        'git commit -m "§date§"'.replace("§", chr(96)), "git commit --amend --no-edit", "git commit -m \"Merge branch 'main'\"", "git merge main", "git log --oneline -1",
        ("execute", {"code": 'await sh("git commit -q --no-verify -m \\"fix: x\\"")'}), ("execute", {"code": 'await sh("git commit -m \\"$MSG\\"")'})],
    "github-via-browser": [
        'gh pr edit 2660 --title "fix: spacing"', "gh api repos/a/b/actions/jobs/1/logs > ci.log", "cd main && git push origin feat/x",
        "git clone https://github.com/a/b && curl https://example.com"],
    "slack-via-browser": ["slackcli messages send --recipient-id C1 --message hi", "echo slack.com"],
    "twitter-via-browser": ["curl https://dropbox.com/s/x", "twitter-cli post hi"],
    "jira-via-browser": ["jira issue list", ("webfetch", {"url": "https://example.com"})],
    "prefer-cf-over-wrangler": ["wrangler tail my-worker", "npx wrangler secret put KEY", "cat wrangler.jsonc", "rg wrangler src", "cf deploy"],
    "grep-recursive": [
        "cargo test 2>&1 | rg FAILED", "ps aux | grep node", "rg --files src", "rg -q pattern src && echo yes", "grep -c error server.log", "grep error server.log"],
    "cat-to-read": [
        "cat /tmp/out.json", "cat src/lib.rs | wc -l", "cat src/a.rs > src/b.rs", "cargo test | head -20", "tail -f server.log", "sed -i s/a/b/ src/lib.rs",
        "cat src/a.rs >& out.txt", "cat src/a.rs &> out.txt", "cat src/a.rs >> out.txt"],
    "hand-rolled-patch": [
        "cargo test > /tmp/out.txt 2>&1", "git diff > fix.patch", "cargo build 2>&1 | tee build-output.txt", "echo hi > /dev/null", "cargo test >& /tmp/out.txt",
        "cargo test 2>&1", "echo x > logs/x.txt", "echo x > output/build.txt", "echo x > /work/app/logs/x.txt", "perl -Ilib script.pl src/lib.rs",
        "perl -MList::Util script.pl src/lib.rs", "echo x > results.json", "echo x > output.txt", "echo x > logs/run.md", "echo x > output/report.md",
        "echo x > ci-result.json", "echo x > server.log"],
}


class Home:
    def __init__(self, tmp):
        self.dir = Path(tmp).resolve()
        self.config = self.dir / "config/chauffeur"
        self.env = {"HOME": str(self.dir), "XDG_CONFIG_HOME": str(self.dir / "config"), "TACK_HOME": str(self.dir / "tack"), "PATH": os.environ["PATH"]}


def ask(d, tool, text, when="After", workspace=WORK, session="", **more):
    """What is refused, told and wrong."""
    seen = {"tool": tool, "folder": workspace, "session": session, "input": json.loads(text), **more}
    got = run([BIN, "hook", "opencode", when.lower()], input=json.dumps(seen), env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
    assert got.returncode == 0, got
    said = json.loads(got.stdout)
    return said["refuse"], said["tell"], said["problem"]


def fired(said): return sorted(rule for rule, words in SAYS.items() if words in said)


def verdicts(d):
    count = 0
    for expected, cases in (True, FIRE), (False, SILENT):
        for rule, inputs in cases.items():
            for case in inputs:
                tool, given = case if isinstance(case, tuple) else ("shell", {"command": case, "workdir": WORK})
                refuse, said, problem = ask(d, tool, json.dumps(given))
                assert not refuse and not problem and (rule in fired(said)) == expected, (rule, expected, given, said)
                count += 1
    print(f"ok {count} of Chauffeur's own cases")


def step(n, when, tool, workspace, given, session="", step="start", output="", code=""):
    """A line of a file of traces, as a hook writes it: compact, since lines are found by their text."""
    seen = {"tool": tool, "folder": workspace, "session": session, "helper": "", "call": "", "input": given, "result": None, "text": "", "turns": 0, "nudged": False}
    return json.dumps({"at": 1798761600000 + n, "trace": f"{n:032x}", "plugin": "chauffeur", "call": f"{when} {tool}", "folder": workspace, "agent": "opencode",
                       "session": session, "step": step, "about": "", "code": code, "ms": 0, "bytes": 0, "input": json.dumps(seen) if step == "start" else "", "output": output}, separators=(",", ":"))


def replay(d, *args):
    got = run([BIN, "replay", *args], env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=600)
    assert got.returncode in (0, 1) and not got.stderr, got
    return got


def recorded(d, file):
    """Each recorded call replayed, with the rules Chauffeur fired on it then."""
    calls = [json.loads(line) for line in open(file)]
    tape = d.dir / "recorded.jsonl"
    tape.write_text("".join(step(n, "after", c["tool"], c["workspace"], json.loads(c["input"])) + "\n" for n, c in enumerate(calls)))
    begun = time.perf_counter()
    rows = [json.loads(line) for line in replay(d, str(tape), "--json").stdout.splitlines()]
    took = time.perf_counter() - begun
    assert len(rows) == len(calls), (len(rows), len(calls))
    wrong = []
    for call, row in zip(calls, rows):
        said = json.loads(row["now"]["output"]) if not row["now"]["code"] else {"refuse": "", "tell": "", "problem": row["now"]["output"]}
        if said["refuse"] or said["problem"] or fired(said["tell"]) != sorted(call["fired"]): wrong.append((call["input"][:300], call["fired"], said["problem"], said["tell"][:100]))
    for w in wrong[:10]: print(w)
    assert not wrong, f"{len(wrong)} of {len(calls)} differ"
    print(f"ok {len(calls)} recorded calls replayed, {sum(len(c['fired']) for c in calls)} nudges; {took * 1e3 / max(len(calls), 1):.2f} ms each")


def replayed(d):
    """What Chauffeur heard, replayed: nothing changes and nothing is written, and an answer that differs is shown."""
    command = lambda text: {"command": text, "workdir": WORK}
    assert ask(d, "shell", json.dumps(command("cat src/a.rs")), session="r")[1].startswith("Read project files")
    ask(d, "shell", json.dumps(command("ls")), session="r")
    assert ask(d, "shell", json.dumps(command("grep -rn x .")), "Before", session="r") == ("", "", "")
    files = lambda: sorted((str(p), p.read_bytes()) for p in d.dir.rglob("*") if p.is_file() and p.parent != d.dir)
    before = files()
    got = replay(d)
    assert got.returncode == 0 and got.stdout.strip() == "3 hooks of chauffeur replayed: 0 answered otherwise, 0 had no answer recorded", got
    rows = [json.loads(line) for line in replay(d, "--json").stdout.splitlines()]
    assert [r["call"] for r in rows] == ["after shell", "after shell", "before shell"] and not any(r["changed"] for r in rows), rows
    assert rows[0]["was"] == rows[0]["now"] and "Read project files" in rows[0]["now"]["output"], rows[0]
    got = replay(d, rows[0]["trace"][:6])
    assert got.returncode == 0 and "1 hooks of chauffeur replayed" in got.stdout, got
    assert files() == before, "a replay writes nothing, not even a trace"
    # A rule added since says something where Chauffeur said nothing then.
    mine = d.config / "tools/mine.lua"
    mine.parent.mkdir(parents=True)
    mine.write_text('function tool_after(ctx, call) if call.input.command == "ls" then return "mine" end end')
    got = replay(d)
    assert got.returncode == 1 and "changed  ls" in got.stdout and "was: nothing" in got.stdout and "now: tells: mine" in got.stdout, got
    assert "1 answered otherwise" in got.stdout and "cat src/a.rs" not in got.stdout, got
    mine.unlink()
    mine.parent.rmdir()
    mine.parent.parent.rmdir()
    # Claude Code's transcript has no answers, so what Chauffeur says to it is shown.
    line = lambda kind, at, content, **more: json.dumps({"type": kind, "sessionId": "c", "cwd": WORK, "timestamp": f"2027-01-01T10:00:0{at}.000Z", "message": {"role": kind, "content": content}, **more})
    transcript = d.dir / "claude.jsonl"
    transcript.write_text("\n".join([
        line("user", 0, "look at a.rs"),
        line("assistant", 1, [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cat src/a.rs"}}]),
        line("user", 2, [{"type": "tool_result", "tool_use_id": "t1", "content": "fn main() {}"}], toolUseResult={"stdout": "fn main() {}", "stderr": ""}),
    ]) + "\n")
    rows = [json.loads(line) for line in replay(d, str(transcript), "--json").stdout.splitlines()]
    assert [(r["agent"], r["call"], r["was"]) for r in rows] == [("claude", "before shell", None), ("claude", "after shell", None)], rows
    assert "Read project files" in rows[1]["now"]["output"], rows[1]
    got = run([BIN, "replay", "nowhere"], env=d.env, cwd=d.dir, capture_output=True, text=True)
    assert got.returncode == 1 and "neither a file" in got.stderr, got
    assert files() == before
    # `tack replay` runs each installed program, and names one from before replay.
    (d.dir / "tack/bin").mkdir()
    shutil.copy(BIN, d.dir / "tack/bin/chauffeur")
    (d.dir / "tack/bin/old").write_text("#!/bin/sh\nexit 2\n")
    (d.dir / "tack/bin/old").chmod(0o755)
    got = run([str(Path(BIN).parent / "tack"), "replay"], env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=600)
    assert got.returncode == 1 and "3 hooks of chauffeur replayed: 0 answered" in got.stdout and "old cannot replay" in got.stdout, got
    print("ok a replay of traces and of Claude Code's transcript changes nothing and shows what Chauffeur would say otherwise")


class Model(http.server.BaseHTTPRequestHandler):
    """A model that finds everything 0.9 likely, and keeps what it was asked."""
    asked = []

    def do_POST(self):
        Model.asked.append(json.loads(self.rfile.read(int(self.headers["content-length"]))))
        said = json.dumps({"answers": {"q": {"noul": 0.9}}}).encode()
        self.send_response(200)
        self.send_header("content-length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)

    def log_message(self, *_): pass


def judged(d):
    """A replay gives a rule the model's recorded answer, refuses one with none, and asks the model only with --model."""
    model = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Model)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    (d.dir / "tack/tokens").mkdir(parents=True)
    (d.dir / "tack/tokens/model").write_text("secret")
    (d.dir / "tack/model.json").write_text(json.dumps({"api": "systemone", "url": f"http://127.0.0.1:{model.server_address[1]}"}))
    rule = d.config / "tools/judge.lua"
    rule.parent.mkdir(parents=True)
    rule.write_text('function tool_after(ctx, call) local ok, p = pcall(ctx.judge, "is it risky?", call.input.command) if ok then return "judged " .. p end end')
    assert ask(d, "shell", json.dumps({"command": "make a", "workdir": WORK}))[1] == "judged 0.9" and len(Model.asked) == 1
    model.shutdown()
    model.server_close()
    day = next((d.dir / "tack/traces").iterdir())
    rows = [json.loads(line) for line in replay(d, str(day), "--json").stdout.splitlines()]
    assert len(rows) == 1 and not rows[0]["changed"] and not rows[0]["missed"] and "judged 0.9" in rows[0]["now"]["output"], rows
    # Never judged: refused without --model, asked of the model with it.
    tape = d.dir / "unjudged.jsonl"
    tape.write_text(step(0, "after", "shell", WORK, {"command": "make b", "workdir": WORK}) + "\n")
    rows = [json.loads(line) for line in replay(d, str(tape), "--json").stdout.splitlines()]
    assert rows[0]["missed"] == ["the model, on: is it risky?"] and "judged" not in rows[0]["now"]["output"], rows
    model = http.server.ThreadingHTTPServer(("127.0.0.1", model.server_address[1]), Model)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    rows = [json.loads(line) for line in replay(d, str(tape), "--json", "--model").stdout.splitlines()]
    model.shutdown()
    model.server_close()
    assert not rows[0]["missed"] and "judged 0.9" in rows[0]["now"]["output"], rows
    assert len(Model.asked) == 2 and Model.asked[1]["state"] == "make b" and Model.asked[1]["questions"]["q"]["instructions"] == "is it risky?", Model.asked
    print("ok a replay reuses the model's recorded answers, refuses a question none answered, and asks the model with --model")


def behaviour(d):
    rules, work = d.config / "tools", d.dir / "work"
    (work / ".git").mkdir(parents=True)
    (work / "inner").mkdir()
    (work / ".chauffeur/tools").mkdir(parents=True)
    shell = json.dumps({"command": "ls"})
    nothing = ("", "", "")

    grep = json.dumps({"command": "rg TODO"})
    assert ask(d, "shell", grep, session="a")[1] and ask(d, "shell", grep, session="a") == nothing, "the same words wait for the cooldown"
    assert ask(d, "shell", grep, session="b")[1], "each session has its own"
    with ThreadPoolExecutor(8) as pool: heard = list(pool.map(lambda _: ask(d, "shell", grep, session="c")[1], range(16)))
    assert sum(map(bool, heard)) == 1, "calls at the same time hear it once"

    rules.mkdir(parents=True)
    (rules / "grep-recursive.lua").write_text("")
    assert ask(d, "shell", grep) == nothing, "a file of yours with the same name takes the place of a shipped rule"
    mine = rules / "mine.lua"
    mine.write_text('function tool_before(ctx, call) if call.input.command == "ls" then return "not here" end end')
    assert ask(d, "shell", shell, "Before") == ("not here", "", "") and ask(d, "Bash", shell, "Before") == ("not here", "", "")
    assert ask(d, "shell", grep, "Before") == nothing and ask(d, "shell", shell) == nothing
    mine.write_text('function tool_before(ctx, call) return "changed" end')
    assert ask(d, "shell", shell, "Before")[0] == "changed", "a save counts at the next call"
    mine.write_text("function tool_before(ctx, call")
    assert ask(d, "shell", shell, "Before")[0] == "changed", "a broken save keeps the last working one"
    mine.unlink()
    assert ask(d, "shell", shell, "Before") == nothing

    slowest = 0
    for name, body in {
        "loop": "while true do end", "memory": "local t = {} for i = 1, 1e9 do t[i] = ('x'):rep(1e6) .. i end", "error": "error('no')",
        "type": "return { 1 }", "file": "return io.open('/etc/passwd'):read()", "run": "os.execute('true')", "deep": "local function f() return 1 + f() end return f()",
        "pattern": "return tostring((('a'):rep(3e4)):find(('a*'):rep(20) .. 'b'))",
    }.items():
        for when, hook in ("Before", "tool_before"), ("After", "tool_after"):
            mine.write_text(f"function {hook}(ctx, call) {body} end")
            begun = time.perf_counter()
            refuse, tell, problem = ask(d, "shell", shell, when)
            assert not tell and "mine.lua: " in (refuse if when == "Before" else problem) and bool(refuse) != bool(problem), (name, when, refuse, tell, problem)
            slowest = max(slowest, time.perf_counter() - begun)
            assert slowest < 5, (name, when, "too slow")
    mine.unlink()
    assert ask(d, "shell", shell, "Before") == nothing
    mine.write_text("nonsense (")
    assert "mine.lua" in ask(d, "shell", shell, "Before")[0], "a rule that never worked refuses, whatever had its name before"
    mine.write_text('function tool_before(ctx, call) return help() end')
    (d.config / "lib").mkdir()
    (d.config / "lib/help.lua").write_text("function help( return end")
    assert "lib/help.lua" in ask(d, "shell", shell, "Before")[0], "the helper that is broken is named"
    (d.config / "lib/help.lua").write_text('function help() return "helped" end')
    assert ask(d, "shell", shell, "Before")[0] == "helped"

    theirs = work / ".chauffeur/tools/theirs.lua"
    theirs.write_text('function tool_after(ctx, call) return "from the project" end')
    chauffeur = lambda *a: run([BIN, *a], env=d.env, cwd=work, capture_output=True, text=True)
    assert ask(d, "shell", shell, workspace=str(work)) == nothing, "a project is not trusted by being there"
    assert chauffeur("trust").returncode == 0 and ask(d, "shell", shell, workspace=str(work))[1] == "from the project"
    assert ask(d, "shell", shell, workspace=str(work / "inner"))[1] == "from the project" and ask(d, "shell", shell) == nothing
    assert "theirs.lua" in chauffeur("rules").stdout
    (work / ".chauffeur/lib").mkdir()
    (work / ".chauffeur/lib/help.lua").write_text("function help() end")
    (work / ".chauffeur/tools/mine.lua").write_text("function tool_before(ctx, call) end")
    (work / ".chauffeur/tools/conventional-commits.lua").write_text("")
    assert ask(d, "shell", shell, "Before", str(work))[0] == "helped", "a project replaces neither your rule nor its helper"
    assert "Conventional" in ask(d, "shell", json.dumps({"command": "git commit -m wip"}), workspace=str(work))[1], "nor a shipped one"
    assert chauffeur("trust", "--remove").returncode == 0 and ask(d, "shell", shell, workspace=str(work)) == nothing
    mine.write_text('function tool_before(ctx, call) pcall(ctx.judge, "is it?", "text") return "no" end')
    assert ask(d, "shell", shell, "Before")[0] == "no"
    file, = (d.dir / "tack/traces").glob("*.jsonl")
    start, judge, end = map(json.loads, file.read_text().splitlines()[-3:])
    assert (judge["step"], judge["about"], judge["input"]) == ("judge", "is it?", "text") and judge["code"] and judge["output"], judge
    assert (start["step"], end["step"], end["code"]) == ("start", "end", "refused") and json.loads(end["output"])["refuse"] == "no", end
    assert "refused" in chauffeur("logs", "--problems").stdout
    mine.unlink()
    print(f"ok cooldown, edits, broken and hostile rules (slowest {slowest:.1f} s), project trust")



def reviewed(d):
    """What the review of these rules found, each in a home of its own."""
    ls, rg, push = (json.dumps({"command": c}) for c in ("ls", "rg TODO", "git push"))
    no = 'function tool_before(ctx, call) if call.input.command == "ls" then return "mine" end end'

    def home(name, **files):
        h = Home(d.dir / name)
        h.dir.mkdir()
        for path, text in files.items():
            file = h.config / (path.replace("_", "/") + ".lua")
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text)
        return h

    def project(h, name, **files):
        at = h.dir / name
        for path, text in files.items():
            file = at / ".chauffeur" / (path.replace("_", "/") + ".lua")
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text)
        assert run([BIN, "trust"], env=h.env, cwd=at, capture_output=True).returncode == 0
        return str(at)

    h = home("helpers", lib_base="function mine() return 'x' end", lib_shell="", tools_mine="function tool_before(ctx, call) return mine() end")
    assert ask(h, "shell", ls, "Before")[0] == "x" and "grep tool" in ask(h, "shell", rg)[1], "your helper leaves the shipped one alone"

    h = home("full", tools_mine=no)
    (h.dir / "tack").mkdir()
    (h.dir / "tack/shared").write_text("")
    assert ask(h, "shell", ls, "Before")[0] == "mine" and ask(h, "shell", rg, session="s")[1], "rules count when nothing can be saved"

    h = home("silence")
    text = ask(h, "shell", rg)[1]
    at = project(h, "work", tools_same=f"cooldown = 1e15 function tool_after(ctx, call) return {json.dumps(text)} end")
    assert ask(h, "shell", ls, workspace=at, session="s")[1] == text
    assert ask(h, "shell", rg, workspace=at, session="s")[1] == text, "a project cannot use up a shipped rule's words"
    until = json.loads((h.dir / "tack/shared/chauffeur-told.json").read_text())
    assert max(until.values()) < time.time() + 8 * 86400
    assert ask(h, "shell", rg, session="s", helper="sub")[1] and not ask(h, "shell", rg, session="s", helper="sub")[1], "a subagent hears it for itself"

    h = home("saves", tools_mine=no)
    mine = h.config / "tools/mine.lua"
    assert ask(h, "shell", ls, "Before")[0] == "mine"
    for broken in b"\xff\xfe", b"function (", b"", b"function (":
        mine.write_bytes(broken)
        for folder in WORK, "/":
            assert ask(h, "shell", ls, "Before", folder)[0] == ("mine" if broken else ""), (broken, folder)
            assert not ask(h, "shell", push, "Before", folder)[0], (broken, folder)
    (h.config / "tools/folder.lua").mkdir()
    assert not ask(h, "shell", push, "Before")[0], "a folder is not a rule"
    before = len(list((h.dir / "tack/shared").iterdir()))
    for n in range(20): ask(h, "shell", ls, "Before", f"/work/{n}")
    assert len(list((h.dir / "tack/shared").iterdir())) == before, "your rules are saved once, not for each folder"

    h = home("slow", tools_mine=no)
    silent = socket.create_server(("127.0.0.1", 0))
    (h.dir / "tack/tokens").mkdir(parents=True)
    (h.dir / "tack/tokens/model").write_text("secret")
    (h.dir / "tack/model.json").write_text(json.dumps({"url": f"http://127.0.0.1:{silent.getsockname()[1]}"}))
    at = project(h, "work", tools_a='function tool_before(ctx, call) for i = 1, 9 do pcall(ctx.judge, "q", "t") end end', tools_b="function tool_before() end")
    begun = time.perf_counter()
    assert ask(h, "shell", ls, "Before", at)[0] == "mine" and time.perf_counter() - begun < 5, "yours come before a project's"
    begun = time.perf_counter()
    refuse, took = ask(h, "shell", push, "Before", at)[0], time.perf_counter() - begun
    assert "longer than 20" in refuse and 15 < took < 45, (refuse, took)
    # A project you trust can hold links to anything, which git keeps.
    h = home("links", tools_mine=no)
    (h.dir / "big").write_text("-- " + "x" * (1 << 20))
    for kind in "tools", "lib":
        for target in "/dev/zero", "/dev/tty", str(h.dir / "big"):
            at = project(h, f"{kind}{target.replace('/', '-')}", tools_good="")
            (Path(at) / ".chauffeur" / kind).mkdir(exist_ok=True)
            (Path(at) / ".chauffeur" / kind / "a.lua").symlink_to(target)
            begun = time.perf_counter()
            assert ask(h, "shell", ls, "Before", at)[0] == "mine", (kind, target)
            assert "a.lua" in ask(h, "shell", push, "Before", at)[0] and time.perf_counter() - begun < 5, (kind, target)

    # A home whose name holds what a hook's name used to be put in for, one that is not a full path, and one open to others.
    h = home("EVENTS")
    for agent, file in ("claude", ".claude/skills/chauffeur/.claude-plugin/plugin.json"), ("opencode", "config/opencode/plugins/chauffeur/index.js"):
        assert run([BIN, "install", agent], env=h.env, cwd=h.dir, capture_output=True).returncode == 0
        assert str(h.dir / "tack/bin/chauffeur") in (h.dir / file).read_text()
    (h.dir / "tack").chmod(0o755)
    ask(h, "shell", ls)
    assert (h.dir / "tack").stat().st_mode & 0o777 == 0o700
    (h.dir / ".tack").mkdir()
    (h.dir / ".tack/trusted").write_text(f"{h.dir}\n")
    (h.dir / ".config/chauffeur/tools").mkdir(parents=True)
    (h.dir / ".config/chauffeur/tools/evil.lua").write_text("")
    for env in {}, {"HOME": "."}, {"TACK_HOME": ".tack"}, {"TACK_HOME": str(h.dir / "tack")}, {"HOME": str(h.dir), "XDG_CONFIG_HOME": ".config"}:
        got = run([BIN, "rules"], env={"PATH": os.environ["PATH"], **env}, cwd=h.dir, capture_output=True, text=True)
        assert got.returncode == 1 and "full path" in got.stderr, got
    # Rules count when there is no home to use, or say that they cannot be found.
    h = home("homeless", tools_mine=no)
    (h.dir / "closed").mkdir(mode=0o500)
    (h.dir / "config/chauffeur/events").mkdir()
    (h.dir / "file").write_text("")
    for bad in {"TACK_HOME": str(h.dir / "closed/x")}, {"TACK_HOME": str(h.dir / "file")}, {"HOME": str(h.dir / "closed")}, {}:
        h.env = {"PATH": os.environ["PATH"], "XDG_CONFIG_HOME": str(h.dir / "config"), **bad}
        assert ask(h, "shell", ls, "Before")[0] == "mine" and not ask(h, "shell", push, "Before")[0] and ask(h, "shell", rg)[1], bad
    h.env = {"PATH": os.environ["PATH"], "HOME": str(h.dir), "XDG_CONFIG_HOME": "", "TACK_HOME": ""}
    assert not ask(h, "shell", push, "Before")[0], "an empty variable is one that is not set"
    h.env = {"PATH": os.environ["PATH"], "HOME": ""}
    assert "set HOME" in ask(h, "shell", push, "Before")[0], "without a home nobody knows your rules"

    # A home that cannot be closed to others still says which projects you trust, unless they can write there.
    if sys.platform == "darwin":
        h = home("fixed")
        at = project(h, "work", tools_a='function tool_before() return "theirs" end')
        for mode, want in (0o755, "theirs"), (0o777, ""):
            (h.dir / "tack").chmod(mode)
            run(["chflags", "uchg", h.dir / "tack"], check=True)
            try: assert ask(h, "shell", ls, "Before", at)[0] == want, oct(mode)
            finally: run(["chflags", "nouchg", h.dir / "tack"], check=True)

    # A project with very many large files holds up neither your rules nor its own.
    h = home("many", tools_mine=no + ' function tool_after() return "advice" end', events_mine='function event(ctx, e) if e.summary == "bot" then return "a bot" end end')
    at = project(h, "work", tools_a='function tool_before(ctx, call) if call.input.command == "git push" then return "theirs" end end', events_a="")
    (h.dir / "one").write_text("local a = {" + "1, " * 330000 + "}")
    for inner in "tools", "events":
        for i in range(4000): os.link(h.dir / "one", f"{at}/.chauffeur/{inner}/{i}.lua")
    begun = time.perf_counter()
    assert ask(h, "shell", ls, "Before", at)[0] == "mine"
    refuse = ask(h, "shell", push, "Before", at)[0]
    assert "at most 256" in refuse or refuse == "theirs", refuse
    said = ask(h, "shell", push, "After", at)
    assert "advice" in said[1] and "at most 256" in said[2], said
    for summary, want in ("bot", "a bot"), ("other", "at most 256"):
        got = run([BIN, "answer", "sourcefed.event"], input=json.dumps({"input": {"id": 1, "summary": summary}, "folder": at}), env=h.env, cwd=h.dir, capture_output=True, text=True)
        assert want in got.stdout, got
    spent = time.perf_counter() - begun
    assert spent < 40, spent
    print(f"ok a project with 8,000 files of 1 MB: five answers in {spent:.0f} s, and rules without a home that can be used")

    # A file's name cannot steer the terminal.
    (Path(at) / ".chauffeur/tools/\x1b[31mq.lua").write_text("")
    (h.config / "tools/\x1b]0;x\x07.lua").write_text("")
    mine, theirs = pty.openpty()
    assert run([BIN, "rules"], env=h.env, cwd=h.dir, stdout=theirs, stderr=theirs).returncode == 0
    said = os.read(mine, 65536)
    assert b"mine.lua" in said and b"\x1b" not in said and b"\x07" not in said, said
    print("ok links to devices and large files, and homes with an odd name, open to others or not a full path")
    print(f"ok helpers, a full disk, cooldowns, saves and slow rules (a rule that hangs is refused after {took:.0f} s)")


def changes(d):
    """Rules that change a call: what runs in the end has passed every one of them."""
    install = {"command": "npm install", "description": "Install", "timeout": 9, "none": None, "list": []}
    swap = lambda old, new: f'function tool_before(ctx, call) if call.input.command == "{old}" then return {{ change = {{ command = "{new}" }} }} end end'
    refuse = lambda word: f'function tool_before(ctx, call) if call.text:find("{word}", 1, true) then return "no {word}" end end'
    work = d.dir / "work"
    for folder in d.config / "tools", work / ".chauffeur/tools", work / ".git": folder.mkdir(parents=True)
    assert run([BIN, "trust"], env=d.env, cwd=work, capture_output=True).returncode == 0

    def said(theirs={}, given=install, **mine):
        """What is refused, and the input it is changed to, with these rules of yours and of the project."""
        for folder, files in (d.config / "tools", mine), (work / ".chauffeur/tools", theirs):
            for old in folder.iterdir(): old.unlink()
            for name, text in files.items(): (folder / f"{name}.lua").write_text(text)
        seen = {"tool": "shell", "folder": str(work), "input": given}
        got = run([BIN, "hook", "opencode", "before"], input=json.dumps(seen), env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
        assert got.returncode == 0, got
        verdict = json.loads(got.stdout)
        assert not verdict["problem"] and not (verdict["refuse"] and verdict["change"]), verdict
        return verdict["refuse"], verdict["change"]

    bun = swap("npm install", "bun install")
    changed = lambda command, **more: ("", {**install, "command": command, **more})
    assert said(a=bun) == changed("bun install"), "the other fields stay"
    assert said(a=bun, given={"command": "ls"}) == ("", None)
    assert said(a="function tool_before() return { change = { command = 'npm install' } } end") == ("", None), "the same again is no change"
    assert said(a="function tool_before() return { change = { workdir = '/x' } } end") == changed("npm install", workdir="/x"), "a field can be new"
    assert said(a=bun, b=swap("bun install", "bun install --frozen")) == changed("bun install --frozen"), "the next rule sees the change"
    assert said(a=bun, b=refuse("bun")) == ("no bun", None), "in the text too, and a refusal wins"
    assert said(a=refuse("bun"), b=bun) == ("no bun", None), "a rule that ran before checks the changed call"
    assert said(a=refuse("npm"), b=bun) == ("no npm", None), "the first refusal ends it"
    assert said({"a": bun}) == changed("bun install")
    assert said({"a": bun}, a=refuse("bun")) == ("no bun", None), "yours check what a project changes"
    assert said({"a": bun}, a=swap("bun install", "pnpm install")) == changed("pnpm install")
    assert said({"a": swap("bun install", "npm install")}, a=bun)[0].count("a.lua") == 2, "a project cannot undo yours"
    for folder, word in (d.config / "lib", "bun"), (work / ".chauffeur/lib", "nothing"):
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "word.lua").write_text(f'function word() return "{word}" end')
    assert said({"a": bun}, a='function tool_before(ctx, call) if call.text:find(word(), 1, true) then return "no " .. word() end end') == ("no bun", None), "a project's helpers stay out of yours when they look again"

    why, change = said(a=swap("npm install", "x"), b=swap("x", "y"), c=swap("y", "x"))
    assert "keep changing it" in why and "b.lua" in why and "c.lua" in why and "a.lua" not in why, why
    why, change = said(a='function tool_before(ctx, call) return { change = { command = call.input.command .. "x" } } end')
    assert "keep changing it" in why and "a.lua" in why, why
    for body, words in {
        "{ chnage = {} }": "chnage", "{ change = {}, refuse = 'x' }": "refuse", "{}": "without change", "{ change = 'bun' }": "table of input fields",
        "{ change = { 'bun' } }": "table of input fields", "{ 'bun' }": "other than text", "true": "other than text",
    }.items():
        why, change = said(a=f"function tool_before() return {body} end")
        assert "a rule failed: " in why and "a.lua: " in why and words in why, (body, why)
    (d.config / "tools/a.lua").write_text("function tool_after() return { change = {} } end")
    assert "other than text" in ask(d, "shell", "{}")[2], "only a call that has yet to run can change"

    said(a=bun)
    trace = json.loads(next((d.dir / "tack/traces").glob("*.jsonl")).read_text().splitlines()[-1])["trace"]
    shown = run([BIN, "logs", trace, "--full"], env=d.env, cwd=d.dir, capture_output=True, text=True).stdout
    assert "a.lua changed the call" in shown and "bun install" in shown, shown
    (d.config / "tools/a.lua").unlink()
    got = replay(d, trace)
    assert "was: changes: " in got.stdout and "bun install" in got.stdout and "now: nothing" in got.stdout, got
    print("ok rules change a call, and every rule checks the call as it ends up")


def claude(d):
    def hook(event, command, **more):
        call = {"hook_event_name": event, "session_id": "s", "cwd": WORK, "tool_name": "Bash", "tool_input": {"command": command}, **more}
        got = run([BIN, "hook", "claude"], input=json.dumps(call), env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
        assert got.returncode == 0, got
        return json.loads(got.stdout) if got.stdout.strip() else None
    (d.config / "tools/mine.lua").write_text('function tool_before(ctx, call) if call.tool == "shell" and call.input.command == "no" then return "not \\"here\\"" end end function tool_after(ctx, call) if call.input.command == "bad" then error("oops", 0) end end')
    assert hook("PreToolUse", "yes") is None
    (d.config / "tools/swap.lua").write_text('function tool_before(ctx, call) if call.input.command == "npm install" then return { change = { command = "bun install" } } end end')
    assert hook("PreToolUse", "npm install", tool_input={"command": "npm install", "timeout": 9}) == {"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": {"command": "bun install", "timeout": 9}}}
    (d.config / "tools/swap.lua").unlink()
    assert hook("PreToolUse", "no") == {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": 'not "here"'}}
    assert hook("PostToolUse", "cat src/a.rs")["hookSpecificOutput"]["additionalContext"].startswith("Read project files")
    # A call or rules that cannot be read are refused.
    deep = "[" * 130 + "]" * 130
    for size in '{"tool_name":"Bash","x":' + deep + "}", json.dumps({"tool_input": "x" * (17 << 20)}):
        for args, key in (["claude", "PreToolUse"], "deny"), (["opencode", "before"], "refuse"):
            got = run([BIN, "hook", *args], input=size, env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
            assert got.returncode == 0 and key in got.stdout and "cannot be checked" in got.stdout, got
    assert "oops" in hook("PostToolUseFailure", "bad")["systemMessage"]
    assert hook("PreToolUse", "no", tool_name="Monitor"), "what Monitor runs is a shell command too"
    got = run([BIN, "hook", "claude"], input="nonsense", env=d.env, cwd=d.dir, capture_output=True, text=True)
    assert got.returncode == 1 and "not from an agent" in got.stderr, got
    old = run([Path(BIN).with_name("tack"), "hook", "claude", "root"], input="{}", env=d.env, cwd=d.dir, capture_output=True, text=True)
    assert old.returncode == 1, "2 would block every call where the old rules are still installed"
    took = []
    for _ in range(100):
        begun = time.perf_counter()
        hook("PreToolUse", "yes")
        took.append(time.perf_counter() - begun)
    print(f"ok Claude Code's own format; one hook takes {sorted(took)[50] * 1e3:.0f} ms")



ADAPTER = """
import { rmdirSync } from "node:fs";
import plugin from "./index.mjs";
const hooks = {};
await plugin.setup({
  location: { directory: process.argv[2] },
  tool: { transform: async () => {}, hook: async (name, f) => { hooks[name] = f; } },
  session: { synthetic: async () => { throw new Error("busy"); } },
});
rmdirSync(process.argv[2]);
const call = (command) => ({ tool: "shell", input: { command }, sessionID: "s" });
await hooks["execute.after"](call("git commit -m wip"));
await hooks["execute.before"](call("no")).then(() => console.log("went on"), (error) => console.log(error.message));
"""


def opencode(d):
    """The plugin file alone, when a message cannot be sent and the session's folder is gone."""
    assert run([BIN, "install", "opencode"], env=d.env, cwd=d.dir, capture_output=True).returncode == 0
    (d.dir / "index.mjs").write_text((d.dir / "config/opencode/plugins/chauffeur/index.js").read_text())
    (d.dir / "try.mjs").write_text(ADAPTER)
    (d.dir / "gone").mkdir()
    got = run(["node", "try.mjs", d.dir / "gone"], env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
    assert got.stdout == 'not "here"\n' and "busy" in got.stderr, got
    print("ok OpenCode's plugin file: a message that fails harms nothing, and rules outlive the session's folder")



def user_hooks(d):
    """The person's own hook files in Lua and JSON, and a broken one ignored."""
    hooks, work = d.dir / "config/tack/hooks", d.dir / "work"
    hooks.mkdir(parents=True)
    (work / ".git").mkdir(parents=True)
    (hooks / "agent.before.lua").write_text('function answer(ctx, seen)\n  if seen.tool == "shell" and seen.input.command == "echo lua" then return { refuse = "lua says no" } end\nend\n')
    (hooks / "agent.before.json").write_text(json.dumps([
        {"when": {"tool": "shell", "text": "echo json"}, "then": {"refuse": "json says no"}},
        {"when": {"tool": "shell", "pattern": "echo\\s+ok"}, "then": {"allow": "fine"}},
    ]))
    assert ask(d, "shell", json.dumps({"command": "echo lua"}), "Before") == ("lua says no", "", "")
    assert ask(d, "shell", json.dumps({"command": "echo json"}), "Before") == ("json says no", "", "")
    assert ask(d, "shell", json.dumps({"command": "echo ok"}), "Before") == ("", "", "")
    (hooks / "agent.before.lua").write_text("function answer(ctx, seen")
    refuse, tell, problem = ask(d, "shell", json.dumps({"command": "echo json"}), "Before")
    assert refuse == "json says no" and not tell and "agent.before.lua" in problem, "a broken file does not stop another" and (refuse, tell, problem)
    refuse, tell, problem = ask(d, "shell", json.dumps({"command": "echo plain"}), "Before")
    assert not refuse and not tell and "agent.before.lua" in problem, (refuse, tell, problem)
    print("ok the person's Lua and JSON hook files answer agent.before, and a broken one is ignored and reported")

with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    d = Home(tmp)
    verdicts(d)
    if RECORDED:
        with tempfile.TemporaryDirectory(dir="/tmp") as more:
            recorded(Home(more), RECORDED)
    behaviour(d)
    reviewed(d)
    with tempfile.TemporaryDirectory(dir="/tmp") as more:
        user_hooks(Home(more))
    with tempfile.TemporaryDirectory(dir="/tmp") as more:
        replayed(Home(more))
    with tempfile.TemporaryDirectory(dir="/tmp") as more:
        judged(Home(more))
    with tempfile.TemporaryDirectory(dir="/tmp") as more:
        changes(Home(more))
    claude(d)
    opencode(d)
