"""What programs write down of what they do, and what `logs` shows of it.

    python3 lib/tests/traces.py <folder from build.sh>
"""
import datetime, json, os, sys, tempfile, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from subprocess import DEVNULL, PIPE, Popen, run

OUT = Path(sys.argv[1]).resolve()
SECRET = "sekret-1234567"


class Home:
    def __init__(self, tmp):
        self.at, self.work = Path(tmp) / "h", Path(tmp) / "w"
        (self.at / "tokens").mkdir(parents=True, mode=0o700)
        self.at.chmod(0o700)
        self.work.mkdir()
        (self.at / "tokens/axiom").write_text(SECRET + "\n")
        self.env = {"PATH": os.environ["PATH"], "HOME": tmp, "TACK_HOME": str(self.at)}

    def __call__(self, program, *args, given=None, code=0):
        got = run([OUT / program, *args], input=given, env=self.env, cwd=self.work, capture_output=True, text=True, timeout=60)
        assert got.returncode == code, got
        return got.stdout

    def hook(self, command, session="ses"):
        return self("chauffeur", "hook", "claude", "PreToolUse", given=json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}, "session_id": session, "cwd": str(self.work)}))

    def files(self): return sorted((self.at / "traces").glob("*.jsonl"))
    def lines(self): return [json.loads(l) for f in self.files() for l in f.read_text().splitlines()]


def together(h):
    def one(n): h("files", "write-file", "--path", f"f{n}", "--content", str(n) * 90000)
    with ThreadPoolExecutor(20) as pool: list(pool.map(one, range(100, 200)))
    traces = {}
    for l in h.lines(): traces.setdefault(l["trace"], []).append(l)
    assert len(traces) == 100 and all([l["step"] for l in t] == ["start", "write", "end"] for t in traces.values())
    first = next(iter(traces.values()))[0]
    assert first["bytes"] > 270000 and len(first["input"].encode()) < 66000 and "bytes)" in first["input"][-20:], "a large input is cut, and says so"
    print("ok 100 calls, 20 at once: no line lost or mixed, and large inputs are cut")


def shows(h):
    h.hook(f"git push {SECRET}")
    h("files", "read-text-file", "--path", "../out", code=1)
    for args in ["logs"], ["logs", "--json"], ["logs", "--full"]:
        assert SECRET not in h("tack", *args) and "[axiom]" in h("tack", *args), args
    assert "git push" in h("chauffeur", "logs") and "read_text_file" not in h("chauffeur", "logs"), "a plugin shows its own"
    bad = h("tack", "logs", "--problems")
    assert "fs_denied" in bad and "git push" not in bad, bad
    ident = next(l for l in h("tack", "logs").splitlines() if "git push" in l).split()[2]
    one = h("files", "logs", ident, "--full")
    assert "before shell in claude, session ses" in one and '"command":"git push [axiom]"' in one and SECRET not in one, one
    assert [json.loads(l)["code"] for l in h("tack", "logs", "--json", "--problems").splitlines()] == ["fs_denied"] * 2
    assert "nothing was recorded" in h("tack", "logs", ident, "--json", "--problems")
    assert "nothing was recorded" in h("tack", "logs", "ffffffffffff")
    print("ok logs: all or one, its problems, and never a token")


def stopped(h):
    far = h.work / "far.py"
    far.write_text("import time\ntime.sleep(60)\n")
    p = Popen([OUT / "files", "call"], stdin=PIPE, stdout=DEVNULL, env=dict(h.env, TACK_WORKSPACE=f"|exec {sys.executable} {far}"), cwd=h.work)
    p.stdin.write(json.dumps({"tool": "read_text_file", "args": '{"path": "never-ends"}'}).encode()); p.stdin.close()
    time.sleep(1); p.kill(); p.wait()
    assert any("no end" in l and "never-ends" in l for l in h("tack", "logs", "--problems").splitlines()), h("tack", "logs")
    print("ok a call that was stopped halfway shows as no end")


def follows(h):
    p = Popen([OUT / "tack", "logs", "--follow"], stdout=PIPE, env=h.env, cwd=h.work, text=True)
    try:
        time.sleep(1)
        h.hook("echo while-following")
        until = time.time() + 5
        while "while-following" not in p.stdout.readline(): assert time.time() < until
    finally: p.kill()
    print("ok logs --follow shows a call as it comes")


def ages(h):
    today = h.files()[-1]
    day = lambda n: h.at / "traces" / (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=n)).strftime("%Y-%m-%d.jsonl")
    for n in 1, 6, 8, 30: day(n).write_text("")
    with open(day(5), "wb") as f: f.truncate(1_000_000_001)
    today.unlink()
    h.hook("echo first of the day")
    assert h.files() == [day(1), today], h.files()
    print("ok old days go, and the oldest first when all are too large")


def unwritable(h):
    for f in h.files(): f.unlink()
    (h.at / "traces").chmod(0o500)
    try:
        h.hook("echo x")
        got = h("files", "write-file", "--path", "never", "--content", "x", code=1)
        assert not got, got
    finally: (h.at / "traces").chmod(0o700)
    print("ok without a place to write, hooks go on and files stay closed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        h = Home(tmp)
        for part in together, shows, stopped, follows, ages, unwritable: part(h)
