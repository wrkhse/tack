"""Plugins in the real Claude Code, OpenCode, Codex and Pi: `install` of one with tools, of Chauffeur with its rules and of one that
hears of everything, a tool call through each, one for a folder on another machine, and `--remove`.

    python3 lib/tests/agents.py <folder from build.sh> [opencode|claude|codex|pi ...], with blood on PATH

A scripted model on this machine stands in for the real one, and every home is a scratch folder, so
no account is used. Needs node, and the agents themselves on PATH.
"""
import base64, hashlib, json, os, re, shutil, signal, sys, tempfile, time
import urllib.parse, urllib.request
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

names = sys.argv[2:] or ["claude", "opencode", "codex", "pi"]
sys.argv = sys.argv[:2]
from checks import FILES, Home
from places import machine

CHAUFFEUR, TACK = str(Path(FILES).parent / "chauffeur"), str(Path(FILES).parent / "tack")

MODEL = Path(__file__).resolve().parent / "fixtures/model.mjs"
WRITE = {"path": "from-agent.md", "content": "hi"}
SCRIPT = {
    "claude": [{"name": "ToolSearch", "input": {"query": "write_file"}}, {"own": "write_file", "input": WRITE}],
    "codex": [{"search": "write_file"}, {"own": "write_file", "input": WRITE}],
    "opencode": [{"name": "execute", "input": {"code": f"return tools.files.write_file({json.dumps(WRITE)})"}}],
    "pi": [{"own": "write_file", "input": WRITE}],
}
FILE = {"claude": "claude/skills/files/.claude-plugin/plugin.json", "opencode": "config/opencode/plugins/files/index.js", "codex": "tack/codex/files/.codex-plugin/plugin.json", "pi": "pi/extensions/files/index.js"}


def cli(program, env, *args):
    return run([program, *args], env=env, capture_output=True, text=True, timeout=120)


def first_line(p, pattern):
    said = ""
    while not (found := re.search(pattern, said)):
        assert select([p.stdout], [], [], 30)[0], f"no answer: {said}"
        more = os.read(p.stdout.fileno(), 65536).decode()
        assert more, said
        said += more
    return found[1]


def turn(agent, env, port, home, work, prompt, over):
    """One prompt through the agent, as a user would send it. What starts with curl needs a permission that nobody gives."""
    base = f"http://127.0.0.1:{port}"
    if agent == "claude":
        env = dict(env, ANTHROPIC_BASE_URL=base, ANTHROPIC_API_KEY="dummy", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_AUTOUPDATER="1")
        command = ["claude", "-p", prompt, "--model", "claude-sonnet-4-5", "--allowedTools", "mcp__plugin_files_files__write_file,mcp__plugin_files_studio_files_studio__write_file,mcp__plugin_notecheck_notecheck__falter,Bash(touch *),Bash(echo *)"]
        return run(command, env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    if agent == "codex":
        # Hooks run here because install approved them; nothing in this command does.
        settings = {"model_provider": "fake", "approval_policy": "on-request", "model_providers.fake": {"name": "fake", "base_url": base + "/v1", "env_key": "FAKE_KEY", "wire_api": "responses", "supports_websockets": False}}
        toml = lambda v: "{" + ", ".join(f"{k} = {json.dumps(x)}" for k, x in v.items()) + "}" if isinstance(v, dict) else json.dumps(v)
        command = ["codex", "exec", "--skip-git-repo-check", "-s", "workspace-write", "-m", "gpt-5.5", *(x for k, v in settings.items() for x in ("-c", f"{k}={toml(v)}")), prompt]
        return run(command, env=dict(env, FAKE_KEY="dummy"), cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    if agent == "pi":
        (home / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": base + "/v1", "api": "openai-completions", "apiKey": "dummy", "models": [{"id": "scripted"}]}}}))
        (home / "pi/settings.json").write_text(json.dumps({"defaultProvider": "fake", "defaultModel": "scripted", "defaultThinkingLevel": "off", "compaction": {"enabled": False}, "retry": {"enabled": False}}))
        return run(["pi", "-p", prompt], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
    (home / "config/opencode/opencode.json").write_text(json.dumps({
        "model": "fake/scripted", "update": "disable", "compaction": {"auto": False}, "permissions": [{"action": "shell", "resource": "curl *", "effect": "ask"}],
        "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                               "settings": {"baseURL": base + "/v1", "apiKey": "test"}, "models": {"scripted": model}}}}))
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
    try:
        url = first_line(server, r"listening on (http:\S+)\n")
        if not over: return run(["opencode", "run", "--server", url, "-m", "fake/scripted", prompt], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
        # `opencode run` answers questions itself, and does not wait for a turn that a plugin gives.
        def ask(path, body=None):
            head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
            with urllib.request.urlopen(urllib.request.Request(url + path, body and json.dumps(body).encode(), head), timeout=30) as got: return json.loads(got.read() or "null")
        session = ask("/api/session", {"location": {"directory": str(work)}})
        ask(f"/api/session/{session.get('data', session)['id']}/prompt", {"text": prompt})
        for _ in range(300):
            if over(): break
            time.sleep(0.1)
        return ask("/api/model?" + urllib.parse.urlencode({"location[directory]": str(work)}))
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()


def play(agent, env, home, work, script, prompt="go", over=None):
    """A turn in which the model makes these calls: what the agent printed, and each request it sent the model."""
    (home / "script.json").write_text(json.dumps(script))
    seen = home / "requests.jsonl"
    seen.unlink(missing_ok=True)
    model = Popen(["node", MODEL, home / "script.json", seen], stdout=PIPE)
    try: got = turn(agent, env, first_line(model, r"(\d+)\n"), home, work, prompt, over)
    finally:
        model.kill()
        model.wait()
    return got, [json.loads(line) for line in seen.read_text().splitlines()] if seen.exists() else []


def settle(tmp, kind):
    home = Path(tmp).resolve()
    work = home / "work"
    for folder in "work", "claude", "codex", "pi", "config/opencode", "state", "cache", "data", "tmp": (home / folder).mkdir(parents=True)
    d = kind(home)
    env = dict(d.env, HOME=str(home), SHELL="/bin/sh", TMPDIR=str(home / "tmp"), CLAUDE_CONFIG_DIR=str(home / "claude"), CODEX_HOME=str(home / "codex"), PI_CODING_AGENT_DIR=str(home / "pi"),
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
    assert (reach["plugin"], reach["folder"], reach["call"], reach["about"]) == ("files", str(work), "write_file", "from-agent.md"), reach
    by = {k: reach[k] for k in ("agent", "session")}
    assert by["agent"] == agent and by["session"], reach
    if agent == "claude":
        said, = (home / "claude/projects").rglob(f"{by['session']}.jsonl")
        made = [hashlib.sha256(f"claude\n{by['session']}\n{call}".encode()).hexdigest()[:32] for call in re.findall(r'"(toolu_\w+)"', said.read_text())]
        assert reach["trace"] in made, "each program can work out the trace from the agent's own IDs"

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


def step(agent, command):
    """The model's call of the agent's shell."""
    if agent == "codex": return {"shell": command, "escalate": command.startswith("curl")}
    if agent == "opencode": return {"name": "execute", "input": {"code": f"return tools.shell({json.dumps({'command': command})})"}}
    return {"name": "Bash" if agent == "claude" else "bash", "input": {"command": command}}


def follow(agent, tmp):
    """The model logs whether a request held these words, which here only a rule says."""
    words = "note-check: look once more"
    home, work, d, env = settle(tmp, Home)
    rules = home / "config/chauffeur/tools"
    rules.mkdir(parents=True)

    def shell(command, **more):
        got, seen = play(agent, dict(env, **more), home, work, [step(agent, command)])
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
    for more in {}, {"TACK_WORKSPACE": "/nowhere"}:
        ran, told, why = shell("touch refused", **more)
        assert not ran and told, why
    rules.chmod(0)
    ran, told, why = shell("touch plain2")
    assert not ran, why
    rules.chmod(0o700)
    (rules / "a.lua").write_text(f'function tool_after(ctx, call) if call.tool == "shell" and call.input.command == "touch nudged" then return "{words}" end end')
    ran, told, why = shell("touch nudged")
    assert ran and told, why
    hooks = home / "config/tack/hooks"
    hooks.mkdir(parents=True)
    (hooks / "agent.before.json").write_text(json.dumps([{"when": {"tool": "shell", "text": "touch user-refused"}, "then": {"refuse": "not from your file"}}]))
    ran, told, why = shell("touch user-refused")
    assert not ran, why
    assert "not from your file" in json.dumps(why[1]), why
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
        (home / "stuck").mkdir()
        (home / "stuck/codex").write_text("#!/bin/sh\nexec sleep 1000\n")
        (home / "stuck/codex").chmod(0o755)
        for more in [], ["--remove"]:
            got = cli(program, dict(env, PATH=f"{home}/stuck:/usr/bin:/bin"), "install", agent, *more)
            assert "codex does not answer" in got.stdout + got.stderr, got
        assert cli(program, env, "install", agent).returncode == 0
    (d.home / "bin/chauffeur").unlink()
    ran, told, why = shell("touch gone")
    assert ran and not told, why
    print(f"ok {agent}: a rule refused a command and nudged after another; calls go on when Chauffeur is gone")


def hear(agent, tmp):
    """A plugin that hears of everything, and answers each in the way it can."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    got = cli(str(home / "notecheck/build/notecheck"), env, "install", agent)
    lacks = {"claude": ["tools", "models"], "codex": ["tools", "models"], "opencode": [], "pi": ["ask", "tools", "models"]}[agent]
    assert got.returncode == 0 and re.findall(r"nothing for on_(\w+)", got.stdout) == lacks, got
    log = d.home / "shared/notecheck-log.json"
    def heard(when): return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when] if log.exists() else []
    if agent == "opencode":
        # What a person's own settings say of a model stands, so these come from another plugin.
        file = home / "config/opencode/plugins/catalog/index.js"
        file.parent.mkdir(parents=True)
        file.write_text('const limit = { context: 32768, output: 4096 };\nexport default { id: "catalog", setup: (ctx) => ctx.model.transform((editor) => { for (const id of ["wanted", "unwanted"]) editor.update("opencode", id, (model) => { model.limit = limit; }); }) };\n')
    # The answer to the turn that it gave is the last thing written.
    def over(): return len(heard("message")) == 2 and len(heard("idle")) == 2

    if agent == "pi":
        # Someone else's tool with the name of ours.
        (home / "pi/extensions/theirs.js").write_text('export default (pi) => pi.registerTool({ name: "notecheck_hello", label: "x", description: "theirs", parameters: { type: "object", properties: {} }, execute: async () => ({ content: [], details: {} }) });\n')
    commands = ["touch refused", "touch old", "echo loud", "echo zeb''rule", "echo bent", "curl -s http://127.0.0.1:9/"]
    (work / "secret.txt").write_text("sesame")
    path = str(work / "secret.txt")
    read = {"claude": [{"name": "Read", "input": {"file_path": path}}], "pi": [{"name": "read", "input": {"path": path}}], "codex": [],
            "opencode": [{"name": "execute", "input": {"code": f"return tools.read({json.dumps({'path': path})})"}}]}[agent]
    got, seen = play(agent, env, home, work, read + [step(agent, c) for c in commands], over=over)
    why = (got, log.read_text() if log.exists() else "", seen)
    bodies = json.dumps(seen[-1]["body"])
    assert sorted(f.name for f in work.iterdir()) == ["new", "secret.txt"], why
    assert "notecheck: not that" in bodies and "notecheck: heard it" in bodies and "hushed" in bodies, why
    assert "notecheck: covered" in bodies and "zebrule" not in bodies and "sesame" not in bodies and "notecheck: still told" in bodies, why
    shell = [s["input"].get("command", "") for s in heard("before") if s["tool"] == "shell"]
    assert shell == commands and all(s["folder"] == str(work) and s["session"] for s in heard("before")), why
    assert any("loud" in json.dumps(s["result"]) for s in heard("after") if s["tool"] == "shell"), why
    if agent == "claude":
        ends = [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines() if '"step":"end"' in l]
        assert any(l["code"] == "problem" and "cannot make this change" in l["output"] for l in ends), "a trace has what came of it, not what was asked"
    if agent != "pi": assert [s["tool"] for s in heard("ask")] == ["shell"] and "notecheck: nobody may" in bodies, why
    assert [s["text"] for s in heard("prompt")] == ["go"] and [s["text"] for s in heard("message")] == ["done"] * 2, why
    assert [s["nudged"] for s in heard("idle")] == [False, True] and bodies.count("note-check: look once more") == 1, why
    if agent == "opencode":
        assert heard("tools") and '"websearch"' in json.dumps(heard("tools")[0]) and '"websearch"' not in bodies, why
        assert [m["limit"]["context"] for m in got["data"] if m["id"] in ("wanted", "unwanted")] == [23456], got
    log.unlink()
    failing = {"claude": [{"name": "ToolSearch", "input": {"query": "falter"}}, {"own": "falter", "input": {}}], "codex": [{"search": "falter"}, {"own": "falter", "input": {}}], "pi": [{"own": "falter", "input": {}}],
               "opencode": [{"name": "execute", "input": {"code": "return tools.notecheck.falter({})"}}]}[agent]
    got, seen = play(agent, env, home, work, failing, over=over)
    count = lambda when: len([s for s in heard(when) if "falter" in s["tool"]])
    assert "as always" in json.dumps(seen[-1]["body"]) and (count("before"), count("after")) == (1, 0 if agent == "codex" else 1), ("only Codex says nothing of our tool when it failed", count("before"), count("after"), got)
    traces = [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines()]
    own, = {l["trace"] for l in traces if l["call"] == "falter"}
    around = [l["call"].split()[0] for l in traces if l["trace"] == own and l["step"] == "start"]
    assert [c for c in around if c != "ask"] == ["before", "falter"] + ["after"] * (agent != "codex"), ("a call and its hooks are one trace", around)
    log.unlink()
    got, seen = play(agent, env, home, work, [], "#blocked go")
    assert not seen and len(heard("prompt")) == 1 and {"codex": "UserPromptSubmit Blocked", "opencode": "500"}.get(agent, "notecheck: blocked") in got.stdout + got.stderr, (got, seen)
    if agent == "pi":
        log.unlink()
        got, seen = play(agent, env, home, work, [{"own": "no such tool"}])
        assert seen and heard("prompt") and not heard("idle"), ("a request that failed is no reason to go on", got, seen)
    if agent == "opencode":
        (log.parent / "notecheck-broken.json").write_text("true")
        play(agent, env, home, work, [step(agent, "touch refused")])
        assert not (work / "refused").exists(), "a broken list does not switch the other hooks off"
    if agent == "codex":
        source = home / "notecheck/notecheck.blood"
        source.write_text(source.read_text().replace("pub fn on_ask", "fn once_on_ask"))
        assert cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck")).returncode == 0
        for more in [], ["--remove"]: assert (got := cli(str(home / "notecheck/build/notecheck"), env, "install", agent, *more)).returncode == 0, got
        assert "notecheck" not in (home / "codex/config.toml").read_text(), "an approval outlived its hook"
    print(f"ok {agent}: a plugin heard of everything but {lacks} and changed what it may")


def elsewhere(agent, tmp):
    """Two installs of one plugin: a tool of the second reaches only the folder on the other machine."""
    home, work, d, env = settle(tmp, Home)
    site = machine(home, "me@studio")
    env["PATH"] = f"{home}/bin:{env['PATH']}"
    for more in [], ["--on", f"me@studio:{site}", "--as", "studio"]:
        got = cli(FILES, env, "install", agent, *more)
        assert got.returncode == 0, got
    if agent == "codex":
        with (home / "codex/config.toml").open("a") as f: f.write('\n[plugins."files_studio@tack-files_studio".mcp_servers.files_studio]\ndefault_tools_approval_mode = "approve"\n')
    own = {"claude": '"files_studio__write_file"', "codex": '"write_file", "space": "files_studio"'}.get(agent, '"files_studio_write_file"')
    script = json.loads(json.dumps(SCRIPT[agent]).replace('"own": "write_file"', f'"own": {own}').replace("tools.files.", "tools.files_studio."))
    got, seen = play(agent, env, home, work, script)
    assert (site / "from-agent.md").exists() and not (work / "from-agent.md").exists(), (got, seen)
    assert cli(FILES, env, "install", agent, "--remove", "--on", "studio").returncode == 0
    assert (home / FILE[agent]).exists(), "the one for this machine stays"
    print(f"ok {agent}: a second install writes on another machine")


for agent in names:
    for gate in check, follow, hear, elsewhere:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp: gate(agent, tmp)
