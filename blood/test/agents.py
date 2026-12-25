"""The gate for stage 2: `install` in the real Claude Code and OpenCode, a tool call each, and `--remove`.

    python3 test/agents.py <folder from build.sh> [opencode|claude ...]

A scripted model on this machine stands in for the real one, and every home is a scratch folder, so
no account is used. Needs node, and the agents themselves on PATH.
"""
import json, os, re, shutil, signal, sys, tempfile
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

names = sys.argv[2:] or ["claude", "opencode"]
sys.argv = sys.argv[:2]
from checks import BIN, Daemon

MODEL = Path(__file__).resolve().parents[2] / "test/conformance/model.mjs"
WRITE = {"path": "from-agent.md", "content": "hi"}
SCRIPT = {
    "claude": [{"name": "ToolSearch", "input": {"query": "write_file"}}, {"own": "write_file", "input": WRITE}],
    "opencode": [{"name": "execute", "input": {"code": f"return tools.filesystem.write_file({json.dumps(WRITE)})"}}],
}
FILE = {"claude": "claude/skills/filesystem/.claude-plugin/plugin.json", "opencode": "config/opencode/plugins/filesystem/index.js"}


def tack(env, *args):
    return run([BIN, *args], env=env, capture_output=True, text=True, timeout=30)


def first_line(p, pattern):
    said = ""
    while not (found := re.search(pattern, said)):
        assert select([p.stdout], [], [], 30)[0], f"no answer: {said}"
        more = os.read(p.stdout.fileno(), 65536).decode()
        assert more, said
        said += more
    return found[1]


def turn(agent, env, port, home, work):
    """One prompt through the agent, as a user would send it."""
    base = f"http://127.0.0.1:{port}"
    if agent == "claude":
        env = dict(env, ANTHROPIC_BASE_URL=base, ANTHROPIC_API_KEY="dummy", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_AUTOUPDATER="1")
        command = ["claude", "-p", "go", "--model", "claude-sonnet-4-5", "--allowedTools", "mcp__plugin_filesystem_filesystem__write_file"]
        return run(command, env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
    (home / "config/opencode/opencode.json").write_text(json.dumps({
        "model": "fake/scripted", "update": "disable", "compaction": {"auto": False},
        "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                               "settings": {"baseURL": base + "/v1", "apiKey": "test"}, "models": {"scripted": model}}}}))
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
    try:
        url = first_line(server, r"listening on (http:\S+)\n")
        return run(["opencode", "run", "--server", url, "-m", "fake/scripted", "go"], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()


def check(agent, tmp):
    home = Path(tmp).resolve()
    work = home / "work"
    for folder in "work", "claude", "config/opencode", "state", "cache", "data", "tmp": (home / folder).mkdir(parents=True)
    d = Daemon(home)
    env = dict(d.env, HOME=str(home), SHELL="/bin/sh", TMPDIR=str(home / "tmp"), CLAUDE_CONFIG_DIR=str(home / "claude"),
               **{f"XDG_{k.upper()}_HOME": str(home / k) for k in ("config", "state", "cache", "data")})
    file = home / FILE[agent]
    model = None
    try:
        for bad in ("nobody", "filesystem"), (agent, "../filesystem"), (agent, "missing"):
            assert tack(env, "install", *bad).returncode == 1, bad
        file.parent.mkdir(parents=True)
        file.write_text("someone else's")
        for more in [], ["--remove"]:
            got = tack(env, "install", agent, "filesystem", *more)
            assert got.returncode == 1 and "not written by tack" in got.stderr and file.read_text() == "someone else's", got
        shutil.rmtree(file.parent)
        for _ in range(2):
            got = tack(env, "install", agent, "filesystem")
            assert got.returncode == 0 and "write_file (writes)" in got.stdout, got

        script = home / "script.json"
        script.write_text(json.dumps(SCRIPT[agent]))
        model = Popen(["node", MODEL, script, home / "requests.jsonl"], stdout=PIPE)
        got = turn(agent, env, first_line(model, r"(\d+)\n"), home, work)
        seen = (home / "requests.jsonl").read_text() if (home / "requests.jsonl").exists() else "no requests"
        assert (work / "from-agent.md").exists() and (work / "from-agent.md").read_text() == "hi", (got, seen)
        reach, = d.log()
        by = reach.pop("by")
        assert (reach["plugin"], reach["workspace"], reach["tool"], reach["path"]) == ("filesystem", str(work), "write_file", "from-agent.md"), reach
        assert by and by["harness"] == agent and by["session"] and by["id"], by
        if agent == "claude":
            assert by["id"].startswith("toolu_"), by
            assert list((home / "claude/projects").rglob(f"{by['session']}.jsonl")), f"no such session: {by}"

        (file.parent / "mine").write_text("kept")
        assert tack(env, "install", agent, "filesystem", "--remove").returncode == 0
        assert not file.exists() and (file.parent / "mine").exists(), "only our file goes"
        (file.parent / "mine").unlink()
        assert tack(env, "install", agent, "filesystem").returncode == 0
        d.stop()
        assert tack(env, "install", agent, "filesystem", "--remove").returncode == 0, "removing needs no daemon"
        ours = home / Path(*Path(FILE[agent]).parts[:4 if agent == "opencode" else 3])
        assert not ours.exists() and ours.parent.exists()
        assert "nothing to remove" in tack(env, "install", agent, "filesystem", "--remove").stdout
    finally:
        if model: model.kill(); model.wait()
        if d.p.poll() is None: d.stop()
    print(f"ok {agent}: installed, called as {by}, removed")


for agent in names:
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: check(agent, tmp)
