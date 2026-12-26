"""The gate for stages 2 and 3 in the real Claude Code and OpenCode: `install` of a plugin and of the rules, a
tool call through each, and `--remove`.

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
        command = ["claude", "-p", "go", "--model", "claude-sonnet-4-5", "--allowedTools", "mcp__plugin_filesystem_filesystem__write_file,Bash"]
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


def play(agent, env, home, work, script):
    """A turn in which the model makes these calls: what the agent printed, and each request it sent the model."""
    (home / "script.json").write_text(json.dumps(script))
    seen = home / "requests.jsonl"
    seen.unlink(missing_ok=True)
    model = Popen(["node", MODEL, home / "script.json", seen], stdout=PIPE)
    try: got = turn(agent, env, first_line(model, r"(\d+)\n"), home, work)
    finally:
        model.kill()
        model.wait()
    return got, [json.loads(line) for line in seen.read_text().splitlines()] if seen.exists() else []


def settle(tmp):
    home = Path(tmp).resolve()
    work = home / "work"
    for folder in "work", "claude", "config/opencode", "state", "cache", "data", "tmp": (home / folder).mkdir(parents=True)
    d = Daemon(home)
    env = dict(d.env, HOME=str(home), SHELL="/bin/sh", TMPDIR=str(home / "tmp"), CLAUDE_CONFIG_DIR=str(home / "claude"),
               **{f"XDG_{k.upper()}_HOME": str(home / k) for k in ("config", "state", "cache", "data")})
    return home, work, d, env


def check(agent, tmp):
    home, work, d, env = settle(tmp)
    file = home / FILE[agent]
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

        got, seen = play(agent, env, home, work, SCRIPT[agent])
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
        if d.p.poll() is None: d.stop()
    print(f"ok {agent}: installed, called as {by}, removed")


def follow(agent, tmp):
    """The model logs whether a request held these words, which here only a rule says."""
    words = "note-check: look once more"
    home, work, d, env = settle(tmp)
    rules = d.home / "rules"
    rules.mkdir()

    def shell(command):
        step = {"name": "Bash", "input": {"command": command, "description": "test"}} if agent == "claude" else {"name": "execute", "input": {"code": f"return tools.shell({json.dumps({'command': command})})"}}
        got, seen = play(agent, env, home, work, [step])
        return (work / command.split()[-1]).exists(), any(r.get("nudged") for r in seen), (got, seen)

    try:
        got = tack(env, "install", agent, "rules")
        assert got.returncode == 0, got
        ran, told, why = shell("touch plain")
        assert ran and not told, why
        (rules / "a.lua").write_text(f'function tool_before(call) if call.tool == "shell" and call.input.command == "touch refused" then return "{words}" end end')
        ran, told, why = shell("touch refused")
        assert not ran and told, why
        (rules / "a.lua").write_text(f'function tool_after(call) if call.tool == "shell" and call.input.command == "touch nudged" then return "{words}" end end')
        ran, told, why = shell("touch nudged")
        assert ran and told, why
        d.stop()
        ran, told, why = shell("touch down")
        assert ran and not told, why
        assert tack(env, "install", agent, "rules", "--remove").returncode == 0
    finally:
        if d.p.poll() is None: d.stop()
    print(f"ok {agent}: a rule refused a command and nudged after another; calls go on without the daemon")


for agent in names:
    for gate in check, follow:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp: gate(agent, tmp)
