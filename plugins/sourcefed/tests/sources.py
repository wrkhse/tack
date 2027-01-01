"""Replays recorded polls against our sources, with a curl and a Yab of our own.

    python3 plugins/sourcefed/tests/sources.py <folder from build.sh>
"""
import json, os, shutil, sys, tempfile
from pathlib import Path
from subprocess import run

HERE = Path(__file__).resolve().parent
BIN = str(Path(sys.argv[1]).resolve() / "sourcefed")
SITES = {"api.github.com": {"token": "github"}, "slack.com": {"token": "slack"}, "jira.example": {"token": "jira", "user": "jira-user"}}

STANDIN = '''#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
box = Path(os.environ["REPLAY"])
def take(name):
    left = json.loads((box / name).read_text())
    assert left, "nothing recorded for this request"
    (box / name).write_text(json.dumps(left[1:]))
    return left[0]
def note(name, what):
    with open(box / name, "a") as f: f.write(json.dumps(what) + "\\n")
if sys.argv[0].endswith("curl"):
    args, asked, files = sys.argv[1:], {"method": "GET", "headers": {}}, {}
    while args:
        flag = args.pop(0)
        if flag in ("-q", "-sg"): continue
        value = args.pop(0)
        if flag == "--config":
            # Each token as tack gives it: its file, or itself from Keychain.
            for line in sys.stdin:
                given = json.loads(line.split(" = ", 1)[1])
                name, how, rest = min((given.partition(c) for c in "@=" if c in given), key=lambda p: len(p[0]))
                files[name] = Path(rest).read_text() if how == "@" else rest
        elif flag in ("-H", "--expand-header"):
            name, text = value.split(": ", 1)
            asked["headers"][name.lower()] = text.replace("{{token:trim}}", files.get("token", "").strip())
        elif flag == "--expand-user": asked["headers"]["authorization"] = "Basic " + files["user"].strip() + ":" + files["token"].strip()
        elif flag == "--data-raw": asked["method"], asked["body"] = "POST", value
        elif flag == "--url": asked["url"] = value
    note("asked", asked)
    reply = take("replies")
    sys.stdout.write(reply["text"] if "text" in reply else json.dumps(reply["body"], separators=(",", ":"), ensure_ascii=False) if "body" in reply else "")
    sys.stderr.write(json.dumps({"status": reply.get("status", 200), "headers": {k: [v] for k, v in reply.get("headers", {}).items()}}))
else:
    for line in sys.stdin:
        said = json.loads(line)
        if "id" not in said: continue
        answer = {"result": {}}
        if said["method"] == "tools/call":
            note("called", {"tool": said["params"]["name"], "arguments": said["params"]["arguments"]})
            reply = take("mcp")
            answer = {"error": reply["error"]} if "error" in reply else {"result": {"isError": reply.get("isError", False), "content": [{"type": "text", "text": reply["text"]}]}}
        print(json.dumps({"jsonrpc": "2.0", "id": said["id"], **answer}), flush=True)
'''


def plain(v):
    """Lua has one empty table and no null, so neither may count as a difference."""
    if isinstance(v, dict): return {k: plain(x) for k, x in v.items() if x is not None} or []
    if isinstance(v, list): return [plain(x) for x in v]
    return v


def request(r):
    r = dict(r, headers=dict(r.get("headers", {})))
    if "authorization" in r["headers"]: r["headers"]["authorization"] = "a token"
    if r["headers"].get("content-type") == "application/json": r["body"] = json.loads(r["body"])
    return r


def lines(file): return [json.loads(x) for x in file.read_text().splitlines()] if file.exists() else []


def replay(home, kind, case):
    """One poll. What it shares goes to the next, but not how long to wait, since the recorded times go back and forth."""
    box = home / "box"
    shutil.rmtree(box, ignore_errors=True)
    box.mkdir()
    shutil.rmtree(home / "tack/traces", ignore_errors=True)
    (box / "replies").write_text(json.dumps(case.get("replies") or []))
    (box / "mcp").write_text(json.dumps(case.get("mcpReplies") or []))
    source = dict(case["source"])
    source.pop("type")
    (home / f"tack/shared/sourcefed-{kind}-held.json").unlink(missing_ok=True)
    args = {"source": kind, "input": json.dumps(source), "state": json.dumps({"cursor": case.get("cursor")}), **({"now": case["now"]} if case.get("now") else {})}
    got = run([BIN, "call"], input=json.dumps({"tool": "try_source", "args": json.dumps(args)}), text=True, capture_output=True, timeout=60, cwd=home,
              env={"HOME": str(home), "TACK_HOME": str(home / "tack"), "REPLAY": str(box), "PATH": f"{home}:{os.environ['PATH']}"})
    wrong = []
    def same(what, ours, theirs):
        if plain(ours) != plain(theirs): wrong.append(f"{what}\n    ours   {json.dumps(plain(ours), ensure_ascii=False)}\n    theirs {json.dumps(plain(theirs), ensure_ascii=False)}")
    same("requests", [request(r) for r in lines(box / "asked")], [request(r) for r in case.get("requests") or []])
    same("tool calls", lines(box / "called"), case.get("mcpCalls") or [])
    steps = [l["step"] for f in (home / "tack/traces").glob("*.jsonl") for l in lines(f)]
    same("recorded steps", [steps.count("http"), steps.count("mcp")], [len(lines(box / "asked")), len(lines(box / "called"))])
    if case.get("error"):
        if case["error"] not in str(json.loads(got.stdout).get("Refused")): wrong.append(f"error\n    ours   {got.stdout}{got.stderr}\n    theirs {case['error']}")
        return wrong
    if got.returncode or "Text" not in json.loads(got.stdout): return wrong + [f"failed: {got.stdout}{got.stderr}"]
    ours = json.loads(json.loads(got.stdout)["Text"]["0"])
    if case.get("deferred"): same("wait", ours["got"]["wait"], int(case["replies"][-1]["headers"]["retry-after"]))
    else:
        same("events", [{k: v for k, v in e.items() if k != "mark"} for e in ours["events"] or []], case["events"])
        same("cursor", ours["state"]["cursor"], case["cursorAfter"])
        same("done", bool(ours["got"].get("done")), bool(case["terminal"]))
    return wrong


def main():
    bad = total = 0
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        for name in ("curl", "yab"):
            (home / name).write_text(STANDIN)
            (home / name).chmod(0o755)
        (home / "tack" / "tokens").mkdir(parents=True)
        for name in ("github", "slack", "jira", "jira-user"): (home / "tack" / "tokens" / name).write_text(f"{name}-secret\n")
        (home / "tack" / "access").mkdir()
        (home / "tack" / "access/sourcefed.json").write_text(json.dumps({"sites": SITES, "programs": {"yab": ["yab"]}, "settings": {"jira": "https://jira.example"}}))
        for file in sorted((HERE / "fixtures/polls").glob("*.json")):
            cases = json.loads(file.read_text())["cases"]
            if file.stem == "github":
                body = {"message": "API rate limit exceeded for 192.0.2.1."}
                reply = {"status": 403, "headers": {"x-ratelimit-limit": "0", "x-ratelimit-remaining": "0", "x-ratelimit-reset": "4102444800"}, "body": body}
                cases.append(dict(cases[-1], name="no-token", deferred=False, error="only with a token", replies=[reply]))
            for case in cases:
                total += 1
                wrong = replay(home, file.stem, case)
                bad += bool(wrong)
                print("FAIL" if wrong else "ok  ", file.stem, case["name"])
                for w in wrong: print("  " + w)
    print(f"{total - bad} of {total} recorded polls match")
    sys.exit(bool(bad))


main()
