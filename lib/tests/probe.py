"""What a plugin hears from an MCP tool that fails, and which session its screen is in.

    python3 lib/tests/probe.py <folder from build.sh>
"""
import json, os, shutil, sys, tempfile
from pathlib import Path
from subprocess import PIPE, Popen, run
from checks import FILES, Home

SERVER = r'''
import json, sys
def texts(*all): return [{"type": "text", "text": t} for t in all]
SAID = {"fine": {"content": texts("all", "well")},
        "fails": {"isError": True, "content": [{"type": "image", "data": ""}, *texts("no such issue", "ask for another")]},
        "silent": {"isError": True, "content": []},
        "long": {"isError": True, "content": texts("é" * 1000)}}
for line in sys.stdin:
    asked = json.loads(line)
    if "id" in asked: print(json.dumps({"jsonrpc": "2.0", "id": asked["id"], "result": SAID[asked["params"]["name"]] if asked["method"] == "tools/call" else {}}), flush=True)
'''


def built(tmp):
    shutil.copytree(Path(__file__).resolve().parent / "fixtures/probe", tmp / "probe", ignore=shutil.ignore_patterns("build"))
    run([str(Path(FILES).parent / "tack"), "build", str(tmp / "probe")], env=dict(os.environ, TACK_HOME=str(tmp / "tack-build")), check=True, capture_output=True)
    return str(tmp / "probe/build/probe")


def reasons(probe, d, work):
    (work / "server.py").write_text(SERVER)
    (d.home / "access").mkdir(parents=True, exist_ok=True)
    (d.home / "access/probe.json").write_text(json.dumps({"programs": {"server": [sys.executable, str(work / "server.py")]}}))

    def relay(tool): return run([probe, "relay", "--tool", tool], env=d.env, cwd=work, capture_output=True, text=True, timeout=60)

    assert relay("fine").stdout == "all\nwell\n", relay("fine")
    got = relay("fails")
    assert got.returncode == 1 and "reported the fails failed: no such issue\nask for another" in got.stderr, got
    assert relay("silent").stderr.strip().endswith("reported the silent failed"), relay("silent")
    said = relay("long").stderr
    assert said.count("é") == 250 and "… (2000 bytes)" in said, said
    print("ok an MCP tool that fails says why, up to 500 bytes of it")


def sessions(probe, d, work):
    def text(line): return next(e["props"]["text"] for e in json.loads(line)["view"]["elements"].values() if e["type"] == "Row")

    for args, first in (["opencode:ses_1"], "in opencode:ses_1"), ([], "no session"):
        with Popen([probe, "view", "--follow", *args], env=d.env, cwd=work, stdin=PIPE, stdout=PIPE, text=True) as p:
            assert text(p.stdout.readline()) == first
            p.stdin.write('{"session": "opencode:ses_2"}\n'); p.stdin.flush()
            assert text(p.stdout.readline()) == "in opencode:ses_2"
            p.stdin.write('{"session": ""}\n'); p.stdin.flush()
            assert text(p.stdout.readline()) == "no session"
            p.stdin.close()
            assert p.wait(10) == 0
    print("ok a screen knows its session, also when it changes")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        tmp = Path(tmp).resolve()
        d, work = Home(str(tmp)), tmp / "work"
        work.mkdir(exist_ok=True)
        probe = built(tmp)
        reasons(probe, d, work)
        sessions(probe, d, work)
