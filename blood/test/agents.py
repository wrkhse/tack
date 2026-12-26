"""Plugins in the real Claude Code, OpenCode and Codex: `install` of one with tools and of Chauffeur with its rules, a tool call
through each, and `--remove`.

    python3 test/agents.py <folder from build.sh> [opencode|claude|codex ...]

A scripted model on this machine stands in for the real one, and every home is a scratch folder, so
no account is used. Needs node, and the agents themselves on PATH.
"""
import json, os, re, shutil, signal, sys, tempfile
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

names = sys.argv[2:] or ["claude", "opencode", "codex"]
sys.argv = sys.argv[:2]
from checks import FILES, Home

CHAUFFEUR = str(Path(FILES).parent / "chauffeur")

MODEL = Path(__file__).resolve().parents[2] / "test/conformance/model.mjs"
WRITE = {"path": "from-agent.md", "content": "hi"}
SCRIPT = {
    "claude": [{"name": "ToolSearch", "input": {"query": "write_file"}}, {"own": "write_file", "input": WRITE}],
    "codex": [{"search": "write_file"}, {"own": "write_file", "input": WRITE}],
    "opencode": [{"name": "execute", "input": {"code": f"return tools.files.write_file({json.dumps(WRITE)})"}}],
}
FILE = {"claude": "claude/skills/files/.claude-plugin/plugin.json", "opencode": "config/opencode/plugins/files/index.js", "codex": "tack/codex/files/.codex-plugin/plugin.json"}


def cli(program, env, *args):
    return run([program, *args], env=env, capture_output=True, text=True, timeout=30)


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
        command = ["claude", "-p", "go", "--model", "claude-sonnet-4-5", "--allowedTools", "mcp__plugin_files_files__write_file,Bash"]
        return run(command, env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    if agent == "codex":
        # Hooks run here because install approved them; nothing in this command does.
        settings = {"model_provider": "fake", "approval_policy": "never", "model_providers.fake": {"name": "fake", "base_url": base + "/v1", "env_key": "FAKE_KEY", "wire_api": "responses", "supports_websockets": False}}
        toml = lambda v: "{" + ", ".join(f"{k} = {json.dumps(x)}" for k, x in v.items()) + "}" if isinstance(v, dict) else json.dumps(v)
        command = ["codex", "exec", "--skip-git-repo-check", "-s", "workspace-write", "-m", "gpt-5.5", *(x for k, v in settings.items() for x in ("-c", f"{k}={toml(v)}")), "go"]
        return run(command, env=dict(env, FAKE_KEY="dummy"), cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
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


def settle(tmp, kind):
    home = Path(tmp).resolve()
    work = home / "work"
    for folder in "work", "claude", "codex", "config/opencode", "state", "cache", "data", "tmp": (home / folder).mkdir(parents=True)
    d = kind(home)
    env = dict(d.env, HOME=str(home), SHELL="/bin/sh", TMPDIR=str(home / "tmp"), CLAUDE_CONFIG_DIR=str(home / "claude"), CODEX_HOME=str(home / "codex"),
               **{f"XDG_{k.upper()}_HOME": str(home / k) for k in ("config", "state", "cache", "data")})
    return home, work, d, env


def check(agent, tmp):
    home, work, d, env = settle(tmp, Home)
    def files(*args): return cli(FILES, env, *args)
    file = home / FILE[agent]
    assert files("install", "nobody").returncode == 1
    file.parent.mkdir(parents=True)
    file.write_text("someone else's")
    for more in [], ["--remove"]:
        got = files("install", agent, *more)
        assert got.returncode == 1 and "not written by tack" in got.stderr and file.read_text() == "someone else's", got
    shutil.rmtree(file.parent)
    for _ in range(2):
        got = files("install", agent)
        assert got.returncode == 0 and "write_file (writes)" in got.stdout, got

    if agent == "codex":
        # Codex asks before a tool that writes, and nobody is there to answer.
        with (home / "codex/config.toml").open("a") as f: f.write('\n[plugins."files@tack-files".mcp_servers.files]\ndefault_tools_approval_mode = "approve"\n')
    got, seen = play(agent, env, home, work, SCRIPT[agent])
    assert (work / "from-agent.md").exists() and (work / "from-agent.md").read_text() == "hi", (got, seen)
    reach, = d.log()
    by = reach.pop("by")
    assert (reach["plugin"], reach["workspace"], reach["tool"], reach["path"]) == ("files", str(work), "write_file", "from-agent.md"), reach
    assert by and by["harness"] == agent and by["session"] and by["id"], by
    if agent == "claude":
        assert by["id"].startswith("toolu_"), by
        assert list((home / "claude/projects").rglob(f"{by['session']}.jsonl")), f"no such session: {by}"

    (file.parent / "mine").write_text("kept")
    assert files("install", agent, "--remove").returncode == 0
    assert not file.exists() and (file.parent / "mine").exists(), "only our file goes"
    (file.parent / "mine").unlink()
    assert files("install", agent).returncode == 0
    assert files("install", agent, "--remove").returncode == 0
    ours = home / Path(*Path(FILE[agent]).parts[:4 if agent == "opencode" else 3])
    assert not ours.exists() and ours.parent.exists()
    assert "nothing to remove" in files("install", agent, "--remove").stdout
    if agent == "codex": assert "files" not in (home / "codex/config.toml").read_text(), "Codex forgets it too"
    print(f"ok {agent}: installed, called as {by}, removed")


def follow(agent, tmp):
    """The model logs whether a request held these words, which here only a rule says."""
    words = "note-check: look once more"
    home, work, d, env = settle(tmp, Home)
    rules = home / "config/chauffeur/tools"
    rules.mkdir(parents=True)

    def shell(command):
        step = {"shell": command} if agent == "codex" else {"name": "Bash", "input": {"command": command, "description": "test"}} if agent == "claude" else {"name": "execute", "input": {"code": f"return tools.shell({json.dumps({'command': command})})"}}
        got, seen = play(agent, env, home, work, [step])
        return (work / command.split()[-1]).exists(), any(r.get("nudged") for r in seen), (got, seen)

    program = home / "chauffeur"
    shutil.copy(CHAUFFEUR, program)
    settings = home / "codex/config.toml"
    settings.write_text('# mine\nmodel_verbosity = "low"\n\n[hooks.state."someone@else:hooks/hooks.json:stop:0:0"]\ntrusted_hash = "sha256:1"\n')
    before = settings.read_text()
    got = cli(program, env, "install", agent)
    assert got.returncode == 0 and ("approved its 2 hooks" in got.stdout) == (agent == "codex"), got
    ran, told, why = shell("touch plain")
    assert ran and not told, why
    (rules / "a.lua").write_text(f'function tool_before(ctx, call) if call.tool == "shell" and call.input.command == "touch refused" then return "{words}" end end')
    ran, told, why = shell("touch refused")
    assert not ran and told, why
    (rules / "a.lua").write_text(f'function tool_after(ctx, call) if call.tool == "shell" and call.input.command == "touch nudged" then return "{words}" end end')
    ran, told, why = shell("touch nudged")
    assert ran and told, why
    assert cli(program, env, "install", agent, "--remove").returncode == 0
    assert settings.read_text().strip() == before.strip(), "the person's own settings stay as they were"
    ran, told, why = shell("touch removed")
    assert ran and not told, why
    assert cli(program, env, "install", agent).returncode == 0
    if agent == "codex":
        without = dict(env, PATH="/usr/bin:/bin")
        got = cli(program, without, "install", agent)
        assert got.returncode == 1 and "codex cannot be started" in got.stderr, got
        assert cli(program, without, "install", agent, "--remove").returncode == 0 and not (d.home / "codex/chauffeur").exists()
        assert cli(program, env, "install", agent).returncode == 0
    program.unlink()
    ran, told, why = shell("touch gone")
    assert ran and not told, why
    print(f"ok {agent}: a rule refused a command and nudged after another; calls go on when Chauffeur is gone")


for agent in names:
    for gate in check, follow:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp: gate(agent, tmp)
