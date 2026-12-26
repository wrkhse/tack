"""Chauffeur's rules for tool calls, in Lua, give today's Chauffeur's verdicts; and the ways rules can go wrong.

    python3 test/rules.py <folder from build.sh> [recorded.jsonl]

The cases are those of Chauffeur's own capabilities/rules/tests/shipped_code.rs. A recorded file has one
call per line, { tool, workspace, input, fired }, with the rules that Chauffeur itself fired on it.
"""
import json, os, sys, tempfile, time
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


def ask(d, tool, text, when="After", workspace=WORK, session=""):
    """What is refused, told and wrong."""
    seen = {"when": when, "tool": tool, "folder": workspace, "session": session, "input": json.loads(text)}
    got = run([BIN, "hook", "opencode"], input=json.dumps(seen), env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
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


def recorded(d, file):
    wrong, took, hits = [], [], Counter()
    for line in open(file):
        call = json.loads(line)
        begun = time.perf_counter()
        refuse, said, problem = ask(d, call["tool"], call["input"], workspace=call["workspace"])
        took.append(time.perf_counter() - begun)
        hits.update(call["fired"])
        if refuse or problem or fired(said) != sorted(call["fired"]): wrong.append((call["input"][:300], call["fired"], problem, said[:100]))
    took.sort()
    for w in wrong[:10]: print(w)
    assert not wrong, f"{len(wrong)} of {len(took)} differ"
    print(f"ok {len(took)} recorded calls, {sum(hits.values())} nudges; median {took[len(took) // 2] * 1e3:.1f} ms, 99% {took[len(took) * 99 // 100] * 1e3:.1f} ms, worst {took[-1] * 1e3:.0f} ms")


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
    mine.unlink()
    print(f"ok cooldown, edits, broken and hostile rules (slowest {slowest:.1f} s), project trust")


def claude(d):
    def hook(event, command, **more):
        call = {"hook_event_name": event, "session_id": "s", "cwd": WORK, "tool_name": "Bash", "tool_input": {"command": command}, **more}
        got = run([BIN, "hook", "claude"], input=json.dumps(call), env=d.env, cwd=d.dir, capture_output=True, text=True, timeout=60)
        assert got.returncode == 0, got
        return json.loads(got.stdout) if got.stdout.strip() else None
    (d.config / "tools/mine.lua").write_text('function tool_before(ctx, call) if call.tool == "shell" and call.input.command == "no" then return "not \\"here\\"" end end function tool_after(ctx, call) if call.input.command == "bad" then error("oops", 0) end end')
    assert hook("PreToolUse", "yes") is None
    assert hook("PreToolUse", "no") == {"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": 'not "here"'}}
    assert hook("PostToolUse", "cat src/a.rs")["hookSpecificOutput"]["additionalContext"].startswith("Read project files")
    assert "oops" in hook("PostToolUseFailure", "bad")["systemMessage"]
    got = run([BIN, "hook", "claude"], input="nonsense", env=d.env, cwd=d.dir, capture_output=True, text=True)
    assert got.returncode == 1 and "not a tool call" in got.stderr, got
    took = []
    for _ in range(100):
        begun = time.perf_counter()
        hook("PreToolUse", "yes")
        took.append(time.perf_counter() - begun)
    print(f"ok Claude Code's own format; one hook takes {sorted(took)[50] * 1e3:.0f} ms")


with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
    d = Home(tmp)
    verdicts(d)
    if RECORDED: recorded(d, RECORDED)
    behaviour(d)
    claude(d)
