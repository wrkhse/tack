"""Plugins in the real Claude Code, OpenCode, Codex and Pi: `install` of one with tools, of one with rules and of one that
hears of everything, a tool call through each, one for a folder on another machine, and `--remove`.

    python3 lib/tests/agents.py <folder from build.sh> [opencode|claude|codex|pi ...], with blood on PATH

A scripted model on this machine stands in for the real one, and every home is a scratch folder, so
no account is used. Needs node, and the agents themselves on PATH.
"""
import base64, hashlib, json, os, re, shlex, shutil, signal, sys, tempfile, time
import urllib.parse, urllib.request
from pathlib import Path
from select import select
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run
from threading import Barrier

names = sys.argv[2:] or ["claude", "opencode", "codex", "pi"]
sys.argv = sys.argv[:2]
from checks import FILES, Home, lines
from places import machine
from providers import Providers

GATE, TACK = str(Path(FILES).parent / "gate"), str(Path(FILES).parent / "tack")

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


def turn(agent, env, port, home, work, prompt, over, pi=None):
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
        (home / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": base + "/v1", "api": "openai-completions", "apiKey": "dummy", "models": [{"id": "scripted"}, {"id": "other"}]}}}))
        settings = {"defaultProvider": "fake", "defaultModel": "scripted", "defaultThinkingLevel": "off", "compaction": {"enabled": False}, "retry": {"enabled": False}}
        settings.update(pi or {})
        (home / "pi/settings.json").write_text(json.dumps(settings))
        return run(["pi", "-p", prompt], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
    model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
    (home / "config/opencode/opencode.json").write_text(json.dumps({
        "model": "fake/scripted", "update": "disable", "compaction": {"auto": False}, "permissions": [{"action": "shell", "resource": "curl *", "effect": "ask"}],
        "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                               "settings": {"baseURL": base + "/v1", "apiKey": "test"}, "models": {"scripted": model, "other": model}}}}))
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
    try:
        url = first_line(server, r"listening on (http:\S+)\n")
        if not over: return run(["opencode", "run", "--server", url, "-m", "fake/scripted", prompt], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
        # `opencode run` answers questions itself, and does not wait for a turn that a plugin gives.
        def ask(path, body=None, method=None):
            head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
            req = urllib.request.Request(url + path, None if body is None else json.dumps(body).encode(), head, method=method)
            with urllib.request.urlopen(req, timeout=30) as got: return json.loads(got.read() or "null")
        session = ask("/api/session", {"location": {"directory": str(work)}})
        sid = session.get("data", session)["id"]
        ask(f"/api/session/{sid}/prompt", {"text": prompt})
        for _ in range(300):
            if over(): break
            time.sleep(0.1)
        got = ask("/api/model?" + urllib.parse.urlencode({"location[directory]": str(work)}))
        if isinstance(got, dict):
            got["_session"] = ask(f"/api/session/{sid}")
            ask(f"/api/session/{sid}", None, "DELETE")
            time.sleep(0.4)
        return got
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()


def play(agent, env, home, work, script, prompt="go", over=None, pi=None):
    """A turn in which the model makes these calls: what the agent printed, and each request it sent the model."""
    (home / "script.json").write_text(json.dumps(script))
    seen = home / "requests.jsonl"
    seen.unlink(missing_ok=True)
    model = Popen(["node", MODEL, home / "script.json", seen], stdout=PIPE)
    try: got = turn(agent, env, first_line(model, r"(\d+)\n"), home, work, prompt, over, pi)
    finally:
        model.kill()
        model.wait()
    return got, [json.loads(line) for line in seen.read_text().splitlines()] if seen.exists() else []


def opencode_play(env, home, work, script, prompt, until, act=None):
    """An OpenCode session through its server API: the prompt, then `act(ask, sid)`, and what the model saw."""
    (home / "script.json").write_text(json.dumps(script))
    seen = home / "requests.jsonl"
    seen.unlink(missing_ok=True)
    model = Popen(["node", MODEL, home / "script.json", seen], stdout=PIPE)
    server = None
    try:
        base = f"http://127.0.0.1:{first_line(model, r'(\d+)\n')}"
        limits = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
        (home / "config/opencode/opencode.json").write_text(json.dumps({
            "model": "fake/scripted", "update": "disable", "compaction": {"auto": False},
            "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                                   "settings": {"baseURL": base + "/v1", "apiKey": "test"},
                                   "models": {"scripted": limits, "other": limits}}},
        }))
        api_env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
        server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=api_env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
        url = first_line(server, r"listening on (http:\S+)\n")
        def ask(path, body=None, method=None):
            head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
            req = urllib.request.Request(url + path, None if body is None else json.dumps(body).encode(), head, method=method)
            with urllib.request.urlopen(req, timeout=30) as got: return json.loads(got.read() or "null")
        session = ask("/api/session", {"location": {"directory": str(work)}})
        sid = session.get("data", session)["id"]
        ask(f"/api/session/{sid}/prompt", {"text": prompt})
        for _ in range(300):
            if until(): break
            time.sleep(0.1)
        if act: act(ask, sid)
    finally:
        if server:
            os.killpg(server.pid, signal.SIGKILL)
            server.wait()
        model.kill()
        model.wait()
    return [json.loads(line) for line in seen.read_text().splitlines()] if seen.exists() else []


def pi_rpc(env, home, work, script, prompt, command=None):
    """One prompt in Pi's RPC mode and an optional command after it: its records, the reply, and what the model saw."""
    (home / "script.json").write_text(json.dumps(script))
    seen = home / "requests.jsonl"
    seen.unlink(missing_ok=True)
    model = Popen(["node", MODEL, home / "script.json", seen], stdout=PIPE)
    pi = None
    err = None
    try:
        base = f"http://127.0.0.1:{first_line(model, r'(\d+)\n')}"
        (home / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": base + "/v1", "api": "openai-completions", "apiKey": "dummy", "models": [{"id": "scripted"}, {"id": "other"}]}}}))
        (home / "pi/settings.json").write_text(json.dumps({"defaultProvider": "fake", "defaultModel": "scripted", "defaultThinkingLevel": "off", "compaction": {"enabled": True, "keepRecentTokens": 0}, "retry": {"enabled": False}}))
        err = open(home / "pi-rpc.err", "wb")
        pi = Popen(["pi", "--mode", "rpc"], cwd=work, env=env, stdin=PIPE, stdout=PIPE, stderr=err, bufsize=0)
        buf = b""
        records = []
        def send(obj):
            pi.stdin.write((json.dumps(obj) + "\n").encode())
            pi.stdin.flush()
        def wait_for(pred, timeout=30):
            nonlocal buf
            end = time.time() + timeout
            while time.time() < end:
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    if not line.strip(): continue
                    rec = json.loads(line)
                    records.append(rec)
                    if pred(rec): return rec
                if select([pi.stdout], [], [], 0.2)[0]:
                    piece = os.read(pi.stdout.fileno(), 65536)
                    if not piece: raise AssertionError("pi ended: " + (home / "pi-rpc.err").read_text()[-2000:])
                    buf += piece
            raise AssertionError("pi rpc timed out: " + json.dumps(records[-10:]))
        send({"id": "p", "type": "prompt", "message": prompt})
        wait_for(lambda r: r.get("type") == "response" and r.get("id") == "p")
        wait_for(lambda r: r.get("type") == "agent_settled")
        reply = None
        if command:
            send({"id": "c", **command})
            reply = wait_for(lambda r: r.get("type") == "response" and r.get("id") == "c")
            time.sleep(0.3)
    finally:
        if pi:
            pi.kill()
            pi.wait()
        if err:
            err.close()
        model.kill()
        model.wait()
    err_text = (home / "pi-rpc.err").read_text() if (home / "pi-rpc.err").exists() else ""
    return records, reply, [json.loads(line) for line in seen.read_text().splitlines()] if seen.exists() else [], err_text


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
    rules = home / "config/gate/tools"
    rules.mkdir(parents=True)

    def shell(command, **more):
        got, seen = play(agent, dict(env, **more), home, work, [step(agent, command)])
        return (work / command.split()[-1]).exists(), any(r.get("nudged") for r in seen), (got, seen)

    program = home / "gate"
    shutil.copy(GATE, program)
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
    (rules / "a.lua").write_text('function tool_before(ctx, call) if call.input.command == "touch asked" then return { change = { command = "touch changed" } } end end')
    ran, told, why = shell("touch asked")
    assert not ran and (work / "changed").exists(), why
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
        assert cli(program, without, "install", agent, "--remove").returncode == 0 and not (d.home / "codex/gate").exists()
        assert cli(program, env, "install", agent).returncode == 0
        (home / "stuck").mkdir()
        (home / "stuck/codex").write_text("#!/bin/sh\nexec sleep 1000\n")
        (home / "stuck/codex").chmod(0o755)
        for more in [], ["--remove"]:
            got = cli(program, dict(env, PATH=f"{home}/stuck:/usr/bin:/bin"), "install", agent, *more)
            assert "codex does not answer" in got.stdout + got.stderr, got
        assert cli(program, env, "install", agent).returncode == 0
    (d.home / "bin/gate").unlink()
    ran, told, why = shell("touch gone")
    assert ran and not told, why
    print(f"ok {agent}: a rule refused a command and nudged after another; calls go on when the plugin is gone")


def strict(agent, tmp):
    """A before hook that fails in any way refuses the call, and nothing else does."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/strict", home / "strict")
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "strict"))).returncode == 0, got
    own, program = str(home / "strict/build/strict"), d.home / "bin/strict"
    assert (got := cli(own, env, "install", agent)).returncode == 0, got

    def shell(*commands):
        began = time.time()
        got, seen = play(agent, env, home, work, [step(agent, c) for c in commands])
        return (work / commands[-1].split()[-1]).exists(), json.dumps([r["body"] for r in seen]), time.time() - began, got

    ran, body, _, got = shell("touch before-fails")
    assert not ran and "strict: broke it broke" in body, (got, body)
    ran, body, _, got = shell("touch after-fails")
    assert ran, (got, body)
    ran, body, took, got = shell("touch before-hangs")
    assert not ran and 50 <= took < 90, (took, got, body)
    hooks = home / "config/tack/hooks"
    hooks.mkdir(parents=True)
    (hooks / "agent.before.lua").write_text("function answer( nonsense")
    ran, body, _, got = shell("touch broken-file")
    assert ran, (got, body)

    real = program.with_name("strict-real")
    program.rename(real)
    program.write_text(f'#!/bin/sh\n[ "$1" = hook ] && kill -9 $$\nexec {shlex.quote(str(real))} "$@"\n')
    program.chmod(0o755)
    ran, body, _, got = shell("touch crashes")
    assert not ran, (got, body)
    real.replace(program)
    ran, body, _, got = shell(f"{own} install {agent} --remove", "touch before-fails-removed")
    assert ran, (got, body)
    assert cli(own, env, "install", agent).returncode == 0
    ran, body, _, got = shell(f"rm {program}", "touch before-fails-gone")
    assert ran, (got, body)
    print(f"ok {agent}: a before hook that fails, hangs or crashes refuses; one removed or gone in an open session does not")


def hear(agent, tmp):
    """A plugin that hears of everything, and answers each in the way it can."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    got = cli(str(home / "notecheck/build/notecheck"), env, "install", agent)
    lacks = {"claude": ["tools", "shell"], "codex": ["tools", "models", "shell"], "opencode": [], "pi": ["ask", "subagent"]}[agent]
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
        (home / "notecheck/calls/ask.hook.blood").unlink()
        assert cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck")).returncode == 0
        for more in [], ["--remove"]: assert (got := cli(str(home / "notecheck/build/notecheck"), env, "install", agent, *more)).returncode == 0, got
        assert "notecheck" not in (home / "codex/config.toml").read_text(), "an approval outlived its hook"
    print(f"ok {agent}: a plugin heard of everything but {lacks} and changed what it may")


def widen(agent, tmp):
    """The wider answers in the hooks: allow, tell, stop, change, several idle turns, and the newer events."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"
    (work / "source.txt").write_text("from-source")

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    def turn(script, prompt="#quiet go", over=None):
        log.unlink(missing_ok=True)
        got, seen = play(agent, env, home, work, script, prompt, over)
        return got, seen, json.dumps([r["body"] for r in seen], sort_keys=True)

    # on_prompt tell reaches the agent, and in OpenCode and Pi change rewrites the text.
    got, seen, body = turn([], "#tell go")
    assert "notecheck: hidden prompt" in body, (agent, got, heard("prompt"))
    got, seen, body = turn([], "#rewrite go")
    if agent in ("opencode", "pi"):
        assert "notecheck: rewritten" in body and "#rewrite" not in body, (agent, got)
    else:
        assert "#rewrite go" in body, (agent, got)

    # on_before tell reaches the agent.
    got, seen, body = turn([step(agent, "touch told")])
    assert (work / "told").exists() and "notecheck: before context" in body, (agent, got, heard("before"))

    # on_after change replaces a failed result too, where the agent takes it; Claude Code only takes the tell.
    got, seen, body = turn([step(agent, "ls no-such-error")])
    if agent == "claude":
        assert "notecheck: failure told" in body, (agent, got, heard("after"))
    else:
        assert "notecheck: turned into a result" in body, (agent, got, heard("after"))

    # on_before allow and on_ask allow skip the person's permission.
    for token in ("curl-allowed-before", "curl-allowed-ask"):
        name = token + ".txt"
        (work / name).unlink(missing_ok=True)
        command = f"curl -s -o {name} file://{work}/source.txt"
        got, seen, body = turn([step(agent, command)])
        assert (work / name).read_text() == "from-source", (agent, name, got, heard("before"), heard("ask"))

    # on_before stop ends the turn before the next call.
    (work / "after-stop").unlink(missing_ok=True)
    got, seen, body = turn([step(agent, "touch stop-first"), step(agent, "touch after-stop")])
    # OpenCode has no stop in execute.before, and Codex 0.180 rejects continue:false on PreToolUse.
    if agent not in ("opencode", "codex"):
        assert not (work / "after-stop").exists(), (agent, got, heard("before"))

    # on_ask change rewrites the input in Claude Code; OpenCode's permission event has no tool input to rewrite.
    if agent == "claude":
        for name in ("curl-change-ask-changed-from.txt", "curl-change-ask-changed-to.txt"): (work / name).unlink(missing_ok=True)
        command = f"curl -s -o curl-change-ask-changed-from.txt file://{work}/source.txt"
        got, seen, body = turn([step(agent, command)])
        assert (work / "curl-change-ask-changed-to.txt").exists() and not (work / "curl-change-ask-changed-from.txt").exists(), (agent, got, heard("ask"))

    # on_idle may give several turns in a row, and turns counts them.
    got, seen, body = turn([], "#turns go", lambda: len(heard("idle")) >= 3)
    assert [s["turns"] for s in heard("idle")] == [0, 1, 2], (agent, heard("idle"))
    assert [s["nudged"] for s in heard("idle")] == [False, True, True], (agent, heard("idle"))
    last = json.dumps(seen[-1]["body"], sort_keys=True)
    assert last.count("note-check: look once more") == 2, (agent, got, seen)

    # Tack stops on_idle after 20 turns in a row. Claude Code has a lower cap of its own.
    if agent == "claude": env["CLAUDE_CODE_STOP_HOOK_BLOCK_CAP"] = "25"
    got, seen, body = turn([], "#runaway go", lambda: len(heard("idle")) >= 21)
    if agent == "claude": env.pop("CLAUDE_CODE_STOP_HOOK_BLOCK_CAP")
    idle = heard("idle")
    assert [s["turns"] for s in idle] == list(range(21)), (agent, len(idle), idle[-1:])
    assert [s["nudged"] for s in idle] == [False] + [True] * 20, (agent, len(idle))
    assert json.dumps(seen[-1]["body"], sort_keys=True).count("note-check: look once more") == 20, (agent, got)

    # A subagent's finish also reaches on_idle, with its helper.
    if agent in ("claude", "codex"):
        log.unlink(missing_ok=True)
        given = {"hook_event_name": "SubagentStop", "session_id": "sub-1", "agent_id": "helper-1", "cwd": str(work), "last_assistant_message": ""}
        got = run([str(d.home / "bin/notecheck"), "hook", agent, "SubagentStop"], input=json.dumps(given), env=env, cwd=work, capture_output=True, text=True, timeout=30)
        assert got.returncode == 0, (agent, got)
        idle = heard("idle")
        assert idle and (idle[-1]["helper"], idle[-1]["session"]) == ("helper-1", "sub-1"), (agent, idle, got)

    # on_after change replaces an MCP tool's result in Codex.
    if agent == "codex":
        got, seen, body = turn([{"search": "hello"}, {"own": "hello", "input": {}}])
        assert "notecheck: changed hello" in body, (agent, got, heard("after"))

    # on_message change replaces the finished reply in Pi.
    if agent == "pi":
        got, seen, body = turn([], "#replace go")
        assert "notecheck: replaced" in body, (agent, got)
    print(f"ok {agent}: wider hooks allow, tell, stop, change and several idle turns")


def typing(agent, tmp):
    """A real shell call, read, write and edit arrive typed in on_before, whatever the agent calls its tools and their fields."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build", "tools.hook.blood"))  # That hook takes `edit` away.
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"
    (work / "a.txt").write_text("one\n")
    a, b = str(work / "a.txt"), str(work / "b.txt")
    code = lambda tool, given: {"name": "execute", "input": {"code": f"return tools.{tool}({json.dumps(given)})"}}
    calls = {
        "claude": [{"name": "Read", "input": {"file_path": a, "limit": 5}}, {"name": "Write", "input": {"file_path": b, "content": "new"}},
                   {"name": "Edit", "input": {"file_path": a, "old_string": "one", "new_string": "two"}}],
        "opencode": [code("read", {"path": a, "limit": 5}), code("write", {"path": b, "content": "new"}), code("edit", {"path": a, "oldString": "one", "newString": "two"})],
        "pi": [{"name": "read", "input": {"path": a, "limit": 5}}, {"name": "write", "input": {"path": b, "content": "new"}},
               {"name": "edit", "input": {"path": a, "edits": [{"oldText": "one", "newText": "two"}]}}],
        "codex": [{"patch": "*** Begin Patch\n*** Add File: b.txt\n+new\n*** Update File: a.txt\n@@\n-one\n+two\n*** End Patch\n"}],
    }[agent]
    got, seen = play(agent, env, home, work, [step(agent, "echo typed"), *calls], "#quiet go")
    rows = [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == "typed"]
    why = (agent, rows, got, seen)
    assert [r["shell"]["command"] for r in rows if r["shell"]] == ["echo typed"], why
    assert [(r["read"]["path"], r["read"]["limit"]) for r in rows if r["read"]] == ([] if agent == "codex" else [(a, 5)]), why
    end = "\n" if agent == "codex" else ""
    changes = [c for r in rows for c in r["changes"]]
    assert len(changes) == 2, why
    made, changed = changes
    assert ([made["path"], changed["path"]]) == (["b.txt", "a.txt"] if agent == "codex" else [b, a]), why
    assert made["what"]["Write"]["content"] == "new" + end, why
    assert [(e["old"], e["new"]) for e in changed["what"]["Edit"]["edits"]] == [("one" + end, "two" + end)], why
    if agent != "claude": assert (work / "a.txt").read_text() == "two\n" and (work / "b.txt").read_text() == "new" + end, why
    print(f"ok {agent}: its shell, {'patch' if agent == 'codex' else 'read, write and edit'} arrive typed")


def patient(agent, tmp):
    """A hook that never answers does not freeze OpenCode or Pi: Tack stops waiting after 60 s."""
    if agent not in ("opencode", "pi"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    program = d.home / "bin/notecheck"
    real = program.with_name("notecheck-real")
    program.rename(real)
    program.write_text(f'#!/bin/sh\nif [ "$1" = "hook" ] && [ "$3" = "prompt" ]; then exec sleep 120; fi\nexec {shlex.quote(str(real))} "$@"\n')
    program.chmod(0o755)
    began = time.time()
    got, seen = play(agent, env, home, work, [], "#quiet go")
    took = time.time() - began
    assert got.returncode == 0 and "done" in got.stdout and seen, (agent, got, seen)
    assert 58 <= took < 90, (agent, took, got)
    print(f"ok {agent}: a stuck hook is given up after a minute, and the turn goes on")


def shells(agent, tmp):
    """on_shell changes what a shell runs: OpenCode's shell, and the person's !command in Pi."""
    if agent not in ("opencode", "pi"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    if agent == "opencode":
        got, seen = play(agent, env, home, work, [step(agent, "touch shell-from")], "#quiet go")
        assert (work / "shell-to").exists() and not (work / "shell-from").exists(), (got, seen, heard("shell"))
        shell = heard("shell")[-1]
        assert (shell["tool"], shell["folder"]) == ("shell", str(work)), (shell, heard("shell"))
        assert all(k in shell["input"] for k in ("command", "cwd", "env", "timeout")), shell
        assert shell["input"]["command"] == "touch shell-from" and shell["input"]["cwd"] == str(work), shell
        print("ok opencode: on_shell changed the environment, folder or time limit of a shell")
        return
    (home / "script.json").write_text("[]")
    pi = Popen(["pi", "--mode", "rpc", "--no-session"], env=env, cwd=work, stdin=PIPE, stdout=PIPE, stderr=STDOUT, text=True)
    try:
        pi.stdin.write(json.dumps({"id": "1", "type": "bash", "command": "touch shell-from"}) + "\n")
        pi.stdin.flush()
        said = ""
        deadline = time.time() + 30
        while time.time() < deadline and f'"id":"1"' not in said.replace(" ", ""):
            assert select([pi.stdout], [], [], 5)[0], ("no answer", said)
            said += pi.stdout.readline()
        assert '"success":true' in said.replace(" ", ""), said
        assert (work / "shell-to").exists() and not (work / "shell-from").exists(), (said, heard("shell"))
        shell = heard("shell")[-1]
        assert shell["tool"] == "shell" and shell["input"] == {"command": "touch shell-from", "cwd": str(work)}, shell
        print("ok pi: on_shell changed the person's !command")
    finally:
        pi.terminate()
        try: pi.wait(timeout=5)
        except Exception: pi.kill(); pi.wait()

def toolmodels(agent, tmp):
    """on_tools changes descriptions and switches tools; on_models picks the model in Pi and blocks a switch in Claude Code."""
    if agent not in ("claude", "opencode", "pi"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    if agent == "opencode":
        got, seen = play(agent, env, home, work, [], "#quiet go")
        assert any("notecheck: changed tool" in json.dumps(s["body"]) for s in seen), ("on_tools", got, [s["body"] for s in seen])
        assert heard("tools"), "on_tools ran"
        assert json.dumps(heard("tools")[0]).find("\"Say hi\"") >= 0, heard("tools")[0]
        print("ok opencode: on_tools changed a tool's description")
        return
    if agent == "pi":
        (home / "script.json").write_text("[]")
        requests = home / "requests.jsonl"
        model = Popen(["node", MODEL, home / "script.json", str(requests)], stdout=PIPE)
        port = first_line(model, r"(\d+)\n")
        try:
            models = [{"id": name, "contextWindow": 32768, "maxTokens": 4096} for name in ("wanted", "switch-from", "unwanted", "scripted")]
            (home / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": f"http://127.0.0.1:{port}/v1", "api": "openai-completions", "apiKey": "dummy", "models": models}}}))
            (home / "pi/settings.json").write_text(json.dumps({"defaultProvider": "fake", "defaultModel": "switch-from", "defaultThinkingLevel": "off", "compaction": {"enabled": False}, "retry": {"enabled": False}}))
            got = run(["pi", "-p", "#quiet go"], env=env, cwd=work, stdin=DEVNULL, capture_output=True, text=True, timeout=120)
            assert got.returncode == 0 and "done" in got.stdout, got
            last = json.loads(requests.read_text().splitlines()[-1])
            assert last["body"].get("model") == "wanted", (last["body"].get("model"), last["body"], heard("models"))
            tools = last["body"].get("tools", [])
            names = [(tool.get("function") or {}).get("name") or tool.get("name") for tool in tools]
            assert "edit" not in names and "read" in names, (names, got)
            assert "notecheck: changed tool" in json.dumps(last["body"]), (last["body"], heard("tools"))
            assert heard("tools") and heard("models"), (log.read_text() if log.exists() else "")
            print("ok pi: on_tools switched and renamed tools, and on_models picked the model")
        finally:
            model.kill()
            model.wait()
        return
    settings = home / "claude/skills/notecheck/.claude-plugin/plugin.json"
    assert "PreModelSwitch" in settings.read_text(), settings.read_text()
    given = {"hook_event_name": "PreModelSwitch", "session_id": "s-1", "cwd": str(work), "from_model": "claude-sonnet-4-5", "to_model": "forbidden-model", "source": "command"}
    got = run([str(d.home / "bin/notecheck"), "hook", "claude", "PreModelSwitch"], input=json.dumps(given), env=env, cwd=work, capture_output=True, text=True, timeout=30)
    assert got.returncode == 0 and '"permissionDecision":"deny"' in got.stdout and "notecheck: not that model" in got.stdout, got
    assert heard("models")[-1]["input"].get("to_model") == "forbidden-model", heard("models")[-1]
    allowed = dict(given, to_model="claude-opus-5")
    got = run([str(d.home / "bin/notecheck"), "hook", "claude", "PreModelSwitch"], input=json.dumps(allowed), env=env, cwd=work, capture_output=True, text=True, timeout=30)
    assert got.returncode == 0 and "deny" not in got.stdout, got
    print("ok claude: on_models blocks a model switch and lets another through")

def commands(agent, tmp):
    """A plugin adds slash commands: the command's result is a prompt text the agent runs."""
    if agent not in ("claude", "opencode", "pi"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    if agent == "claude":
        file = home / "claude/skills/notecheck/commands/greet.md"
        assert file.exists() and "Written by tack install" in file.read_text(), file
        got, seen = play(agent, env, home, work, [], "/notecheck:greet Alice")
        assert got.returncode == 0 and "done" in got.stdout, (got, seen)
        body = json.dumps(seen[-1]["body"])
        assert "notecheck: greet the person" in body and "Alice" in body, (got, seen)
        assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent, "--remove").returncode == 0
        assert not file.exists(), "the command file goes too"
        print("ok claude: a plugin adds a slash command and its prompt runs")
        return
    if agent == "pi":
        (home / "script.json").write_text("[]")
        requests = home / "requests.jsonl"
        model = Popen(["node", MODEL, home / "script.json", str(requests)], stdout=PIPE)
        port = first_line(model, r"(\d+)\n")
        models = [{"id": "scripted"}]
        (home / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": f"http://127.0.0.1:{port}/v1", "api": "openai-completions", "apiKey": "dummy", "models": models}}}))
        (home / "pi/settings.json").write_text(json.dumps({"defaultProvider": "fake", "defaultModel": "scripted", "defaultThinkingLevel": "off", "compaction": {"enabled": False}, "retry": {"enabled": False}}))
        pi = Popen(["pi", "--mode", "rpc", "--no-session"], env=env, cwd=work, stdin=PIPE, stdout=PIPE, stderr=STDOUT, text=True)
        try:
            pi.stdin.write(json.dumps({"id": "cmds", "type": "get_commands"}) + "\n")
            pi.stdin.write(json.dumps({"id": "1", "type": "prompt", "message": "/notecheck:greet Alice"}) + "\n")
            pi.stdin.flush()
            said = ""
            deadline = time.time() + 30
            while time.time() < deadline and '"id":"cmds"' not in said.replace(" ", ""):
                assert select([pi.stdout], [], [], 5)[0], ("no command list", said)
                said += pi.stdout.readline()
            listed = [json.loads(line) for line in said.splitlines() if '"cmds"' in line.replace(" ", "")]
            rows = listed[0].get("data", {}).get("commands", [])
            assert any(row.get("name") == "notecheck:greet" and row.get("description") == "Say what to do next" for row in rows), rows
            while time.time() < deadline and not (requests.exists() and "notecheck: greet the person" in requests.read_text()):
                if select([pi.stdout], [], [], 1)[0]:
                    pi.stdout.readline()
                time.sleep(0.05)
            body = requests.read_text() if requests.exists() else ""
            assert "notecheck: greet the person" in body and "Alice" in body, (body, said)
            print("ok pi: a plugin adds a slash command and its prompt runs")
        finally:
            pi.terminate()
            try: pi.wait(timeout=5)
            except Exception: pi.kill(); pi.wait()
            model.kill()
            model.wait()
        return
    (home / "script.json").write_text("[]")
    requests = home / "requests.jsonl"
    modelProc = Popen(["node", MODEL, home / "script.json", str(requests)], stdout=PIPE)
    port = first_line(modelProc, r"(\d+)\n")
    model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
    (home / "config/opencode/opencode.json").write_text(json.dumps({
        "model": "fake/scripted", "update": "disable", "compaction": {"auto": False}, "permissions": [],
        "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                               "settings": {"baseURL": f"http://127.0.0.1:{port}/v1", "apiKey": "test"}, "models": {"scripted": model}}}}))
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
    try:
        url = first_line(server, r"listening on (http:\S+)\n")
        head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
        def ask(path, body=None):
            with urllib.request.urlopen(urllib.request.Request(url + path, body and json.dumps(body).encode(), head), timeout=30) as got:
                return json.loads(got.read() or "null")
        session = ask("/api/session", {"location": {"directory": str(work)}})
        sessionID = session.get("data", session)["id"]
        end = time.time() + 20
        rows = []
        while time.time() < end:
            listed = ask("/api/command?" + urllib.parse.urlencode({"location[directory]": str(work)}))
            rows = listed.get("data", listed) if isinstance(listed, dict) else listed
            if any(row.get("name") == "notecheck:greet" for row in rows): break
            time.sleep(0.1)
        assert any(row.get("name") == "notecheck:greet" and row.get("description") == "Say what to do next" for row in rows), rows
        ask(f"/api/session/{sessionID}/command", {"name": "notecheck:greet", "text": "Alice"})
        while time.time() < end and not (requests.exists() and "notecheck: greet the person" in requests.read_text()):
            time.sleep(0.1)
        body = requests.read_text() if requests.exists() else ""
        assert "notecheck: greet the person" in body and "Alice" in body, body
        print("ok opencode: a plugin adds a slash command and its prompt runs")
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()
        modelProc.kill()
        modelProc.wait()


def subagents(agent, tmp):
    """on_subagent hears a subagent start, with context for it, and finish, with what it returned."""
    if agent == "pi": return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    if agent in ("claude", "codex"):
        settings = home / ("claude/skills/notecheck/.claude-plugin/plugin.json" if agent == "claude" else "tack/codex/notecheck/.codex-plugin/plugin.json")
        assert "SubagentStart" in settings.read_text() and "SubagentStop" in settings.read_text(), settings.read_text()
        start = {"hook_event_name": "SubagentStart", "session_id": "sub-1", "agent_id": "helper-1", "cwd": str(work), "agent_type": "general"}
        got = run([str(d.home / "bin/notecheck"), "hook", agent, "SubagentStart"], input=json.dumps(start), env=env, cwd=work, capture_output=True, text=True, timeout=30)
        assert got.returncode == 0 and "notecheck: helper context" in got.stdout, (agent, got)
        seen = heard("subagent")[-1]
        assert (seen["session"], seen["helper"], seen["result"]) == ("sub-1", "helper-1", None), (agent, seen)
        stop = {"hook_event_name": "SubagentStop", "session_id": "sub-1", "agent_id": "helper-1", "cwd": str(work), "agent_type": "general", "last_assistant_message": "helper result", "stop_hook_active": False}
        got = run([str(d.home / "bin/notecheck"), "hook", agent, "SubagentStop"], input=json.dumps(stop), env=env, cwd=work, capture_output=True, text=True, timeout=30)
        assert got.returncode == 0, (agent, got)
        seen = heard("subagent")[-1]
        assert (seen["session"], seen["helper"], seen["result"]) == ("sub-1", "helper-1", "helper result"), (agent, seen)
        print(f"ok {agent}: on_subagent starts with context and hears the finish")
        return
    child_prompt = "child work #quiet"
    tell = "notecheck: helper context"
    (home / "script.json").write_text(json.dumps([
        {"when": "spawn a helper", "name": "subagent",
         "input": {"agent": "general", "description": "child task", "prompt": child_prompt}},
        {"when": "You are a subagent spawned by another session.", "reply": "helper reply"},
    ]))
    requests = home / "requests.jsonl"
    modelProc = Popen(["node", MODEL, home / "script.json", str(requests)], stdout=PIPE)
    port = first_line(modelProc, r"(\d+)\n")
    model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
    (home / "config/opencode/opencode.json").write_text(json.dumps({
        "model": "fake/scripted", "update": "disable", "compaction": {"auto": False}, "permissions": [],
        "providers": {"fake": {"name": "Fake", "package": "@opencode/ai/providers/openai-compatible",
                               "settings": {"baseURL": f"http://127.0.0.1:{port}/v1", "apiKey": "test"}, "models": {"scripted": model}}}}))
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True)
    try:
        url = first_line(server, r"listening on (http:\S+)\n")
        time.sleep(1)
        head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}

        def ask(path, body=None):
            with urllib.request.urlopen(urllib.request.Request(url + path, body and json.dumps(body).encode(), head), timeout=30) as got:
                return json.loads(got.read() or "null")

        def wait(what, seconds=20):
            end = time.time() + seconds
            while time.time() < end:
                if what(): return True
                time.sleep(0.1)
            return False

        parent = ask("/api/session", {"location": {"directory": str(work)}})
        parentID = parent.get("data", parent)["id"]
        ask(f"/api/session/{parentID}/prompt", {"text": "#quiet spawn a helper"})
        assert wait(lambda: len(heard("subagent")) >= 2 and requests.exists()), ("no start and finish", log.read_text() if log.exists() else "")
        assert wait(lambda: "You are a subagent spawned by another session." in requests.read_text()), "no child model request"
        rows = heard("subagent")
        starts = [r for r in rows if r["result"] is None]
        ends = [r for r in rows if r["result"] is not None]
        assert len(starts) == 1 and len(ends) == 1, rows
        started, ended = starts[0], ends[0]
        tool_input = {"agent": "general", "description": "child task", "prompt": child_prompt}
        assert (started["session"], started["helper"], started["result"], started["input"]) == (parentID, "general", None, tool_input), (started, parentID)
        assert (ended["session"], ended["helper"], ended["result"]) == (parentID, "general", "helper reply"), (ended, parentID)
        seen = [json.loads(line) for line in requests.read_text().splitlines() if line.strip()]
        child_seen = [r for r in seen if "You are a subagent spawned by another session." in json.dumps(r["body"], sort_keys=True)]
        assert child_seen, ("no child request", [r.get("request") for r in seen])
        first = child_seen[0]["body"]
        texts = []
        for message in first.get("messages", []):
            content = message.get("content")
            if isinstance(content, str): texts.append(content)
            elif isinstance(content, list): texts.extend(p.get("text", "") for p in content if isinstance(p, dict) and p.get("type") == "text")
        assert any(f"{child_prompt}\n\n{tell}" in text for text in texts), ("the child's first request lacks the tell", first)
        print("ok opencode: on_subagent hears the subagent tool start with context in its first request and the finish with its reply")
    finally:
        os.killpg(server.pid, signal.SIGKILL)
        server.wait()
        modelProc.kill()
        modelProc.wait()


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


def life(agent, tmp):
    """The newer hooks: a session's start, the model calls, compaction and failure."""
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    def said(seen, word):
        return word in json.dumps([r["body"] for r in seen], sort_keys=True)

    def all_traces():
        return [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines()]

    def direct(event, given):
        return run([str(d.home / "bin/notecheck"), "hook", agent, event], input=json.dumps(given), env=env, cwd=work, capture_output=True, text=True, timeout=30)

    # on_start tells the agent something at the start, and names the session where it can.
    log.unlink(missing_ok=True)
    if agent == "opencode":
        asked = home / "requests.jsonl"
        got, seen = play(agent, env, home, work, [], "#quiet go", over=lambda: heard("start") and asked.exists() and "start context" in asked.read_text())
    else:
        got, seen = play(agent, env, home, work, [], "#quiet go")
    start = heard("start")
    assert start and start[0]["folder"] == str(work) and start[0]["session"] and said(seen, "notecheck: start context"), (agent, got, start, seen)
    if agent == "claude":
        files = list((home / "claude/projects").rglob("*.jsonl"))
        assert any('"customTitle":"notecheck start"' in f.read_text() for f in files), (agent, "on_start title", files)
    elif agent == "opencode":
        assert got["_session"]["data"]["title"] == "notecheck start", (agent, "on_start title", got.get("_session"))
    elif agent == "pi":
        files = list((home / "pi/sessions").rglob("*.jsonl"))
        assert any('"name":"notecheck start"' in f.read_text() for f in files), (agent, "on_start title", files)
    else:
        traces = [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines()]
        assert any("on_start: codex cannot make this change" in l["output"] for l in traces if l["step"] == "end"), "codex says on_start title did less"
    # on_end hears the session finish, and changes nothing.
    end = heard("end")
    assert end and end[0]["folder"] == str(work) and end[0]["session"], (agent, "on_end", got)

    # on_context tells the model before each call; Claude Code and Codex add it at start and with each prompt only.
    log.unlink(missing_ok=True)
    (work / "ctx").unlink(missing_ok=True)
    got, seen = play(agent, env, home, work, [step(agent, "touch ctx")], "#quiet go")
    context = heard("context")
    assert (work / "ctx").exists() and context and all(s["folder"] == str(work) and s["session"] for s in context), (agent, "on_context", got, context)
    assert seen and all("notecheck: context for each call" in json.dumps(r["body"]) for r in seen), (agent, "on_context body", got, seen)
    if agent in ("claude", "codex"):
        traces = [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines()]
        assert any(l["call"].startswith("context") and "did less" in l["output"] for l in traces if l["step"] == "end"), (agent, "on_context log says it did less")
    # on_compact hears before and after compaction, and cancels, gives instructions or replaces the summary where it may.
    if agent == "opencode":
        def compact_act(want):
            def act(ask, sid):
                ask(f"/api/session/{sid}/compact", {})
                for _ in range(200):
                    if len(heard("compact")) >= want: break
                    time.sleep(0.1)
                time.sleep(0.6)
            return act
        log.unlink(missing_ok=True)
        opencode_play(env, home, work, [], "#compact-change go", lambda: bool(heard("message")), compact_act(2))
        rows = heard("compact")
        after = [r for r in rows if r["result"] is not None]
        assert any(r["result"] is None for r in rows) and after and after[-1]["text"] == "notecheck: compact summary", (agent, "on_compact change", rows)
        log.unlink(missing_ok=True)
        seen = opencode_play(env, home, work, [], "#compact-tell go", lambda: bool(heard("message")), compact_act(2))
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and any(r["result"] is not None for r in rows), (agent, "on_compact tell", rows)
        assert any("notecheck: compact instructions" in json.dumps(r["body"]) for r in seen), (agent, "on_compact instructions", seen)
        log.unlink(missing_ok=True)
        opencode_play(env, home, work, [], "#compact-refuse go", lambda: bool(heard("message")), compact_act(1))
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and not any(r["result"] is not None for r in rows), (agent, "on_compact refuse", rows)
    elif agent == "pi":
        log.unlink(missing_ok=True)
        records, reply, seen, err = pi_rpc(env, home, work, [], "#compact-change go", {"type": "compact"})
        rows = heard("compact")
        after = [r for r in rows if r["result"] is not None]
        assert any(r["result"] is None for r in rows) and after and after[-1]["text"] == "notecheck: compact summary", (agent, "on_compact change", rows, reply, err)
        log.unlink(missing_ok=True)
        records, reply, seen, err = pi_rpc(env, home, work, [], "#compact-tell go", {"type": "compact"})
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and any(r["result"] is not None for r in rows), (agent, "on_compact tell", rows, reply, err)
        assert any("takes no instructions" in l["output"] for l in all_traces() if l["step"] == "end" and l["call"].startswith("compact")), (agent, "on_compact tell did less")
        log.unlink(missing_ok=True)
        records, reply, seen, err = pi_rpc(env, home, work, [], "#compact-refuse go", {"type": "compact"})
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and not any(r["result"] is not None for r in rows), (agent, "on_compact refuse", rows, reply, err)
    elif agent == "claude":
        log.unlink(missing_ok=True)
        base = {"session_id": "compact-1", "cwd": str(work), "trigger": "manual"}
        got = direct("PreCompact", dict(base, hook_event_name="PreCompact", prompt="#compact-change"))
        assert got.returncode == 0 and got.stdout.strip() == "notecheck: compact instructions", (agent, "on_compact instructions", got)
        assert any("cannot make this change" in l["output"] for l in all_traces() if l["step"] == "end" and l["call"].startswith("compact")), (agent, "on_compact change did less")
        got = direct("PostCompact", dict(base, hook_event_name="PostCompact", compact_summary="the new summary"))
        assert got.returncode == 0 and not got.stdout.strip(), (agent, "on_compact after", got)
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and any(r["result"] == "the new summary" and r["text"] == "the new summary" for r in rows), (agent, "on_compact after text", rows)
        got = direct("PreCompact", dict(base, hook_event_name="PreCompact", prompt="#compact-refuse"))
        said_out = json.loads(got.stdout.strip() or "{}")
        assert got.returncode == 0 and said_out.get("decision") == "block" and "no compacting" in said_out.get("reason", ""), (agent, "on_compact refuse", got)
    else:
        log.unlink(missing_ok=True)
        base = {"session_id": "compact-1", "cwd": str(work), "trigger": "manual", "turn_id": "t"}
        got = direct("PreCompact", dict(base, hook_event_name="PreCompact", prompt="#compact-change"))
        assert got.returncode == 0 and "cannot make this change" in got.stdout and "takes no instructions" in got.stdout, (agent, "on_compact change", got)
        got = direct("PostCompact", dict(base, hook_event_name="PostCompact"))
        assert got.returncode == 0, (agent, "on_compact after", got)
        rows = heard("compact")
        assert any(r["result"] is None for r in rows) and any(r["result"] == "" and r["text"] == "" for r in rows), (agent, "on_compact after empty", rows)
        got = direct("PreCompact", dict(base, hook_event_name="PreCompact", prompt="#compact-refuse"))
        assert got.returncode == 0 and json.loads(got.stdout.strip() or "{}").get("continue") is False, (agent, "on_compact refuse", got)

    # on_error hears a failed model call; OpenCode retries with the wait and model, Pi switches model, Claude and Codex listen.
    log.unlink(missing_ok=True)
    if agent == "opencode":
        (work / "retried").unlink(missing_ok=True)
        got, seen = play(agent, env, home, work, [{"fail": 429, "then": step(agent, "touch retried")}], "#error-wait go")
        errors = heard("error")
        assert (work / "retried").exists() and errors and errors[0]["result"] is not None, (agent, "on_error retry", got, errors, seen)
        assert any(r["body"].get("model") == "other" for r in seen), (agent, "on_error model", seen)
        first = next(r for r in seen if isinstance(r.get("step"), dict) and "fail" in r["step"])
        later = next(r for r in seen if r["request"] > first["request"])
        assert later["at"] - first["at"] >= 250, (agent, "on_error wait", first["at"], later["at"])
    elif agent == "pi":
        got, seen = play(agent, env, home, work, [{"fail": 429}], "#quiet go", pi={"retry": {"enabled": True, "maxRetries": 1, "baseDelayMs": 10}})
        errors = heard("error")
        assert errors and errors[0]["result"] and "429" in json.dumps(errors[0]["result"]), (agent, "on_error heard", got, errors, seen)
        assert any(r["body"].get("model") == "other" for r in seen) and "done" in got.stdout, (agent, "on_error model", got, seen)
        assert any("cannot retry" in l["output"] for l in all_traces() if l["step"] == "end" and l["call"].startswith("error")), (agent, "on_error allow did less")
    elif agent == "claude":
        got = direct("StopFailure", {"hook_event_name": "StopFailure", "session_id": "err-1", "cwd": str(work), "error": "rate_limit", "error_details": "429", "last_assistant_message": "API Error"})
        rows = heard("error")
        assert got.returncode == 0 and rows and rows[0]["result"] == "rate_limit" and rows[0]["folder"] == str(work), (agent, "on_error heard", rows, got)
        ends = [l["output"] for l in all_traces() if l["step"] == "end" and l["call"].startswith("error")]
        assert any("cannot make this change" in out and "can only listen" in out for out in ends), (agent, "on_error did less", ends)
    else:
        got = direct("PostModelRequest", {"hook_event_name": "PostModelRequest", "session_id": "err-1", "cwd": str(work), "status": "failed", "error": "overloaded", "turn_id": "t"})
        rows = heard("error")
        assert got.returncode == 0 and rows and rows[0]["result"] == "overloaded" and rows[0]["folder"] == str(work), (agent, "on_error heard", rows, got)
        got = direct("PostModelRequest", {"hook_event_name": "PostModelRequest", "session_id": "err-1", "cwd": str(work), "status": "completed", "turn_id": "t"})
        assert got.returncode == 0 and len(heard("error")) == len(rows), (agent, "on_error ignores completed", got)
        ends = [l["output"] for l in all_traces() if l["step"] == "end" and l["call"].startswith("error")]
        assert any("cannot make this change" in out and "can only listen" in out for out in ends), (agent, "on_error did less", ends)
    log.unlink(missing_ok=True)
    print(f"ok {agent}: the newer hooks work")


def extensions(agent, tmp):
    """Other extensions' events reach the person's hook files and plugin answers."""
    if agent not in ("pi", "opencode"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/notecheck", home / "notecheck", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "notecheck"))).returncode == 0, got
    assert cli(str(home / "notecheck/build/notecheck"), env, "install", agent).returncode == 0
    log = d.home / "shared/notecheck-log.json"

    def heard(when):
        if not log.exists(): return []
        return [r["seen"] for r in map(json.loads, json.loads(log.read_text()).splitlines()) if r["when"] == when]

    hooks = home / "config/tack/hooks"
    hooks.mkdir(parents=True)
    if agent == "pi":
        (hooks / "pi.events:notecheck.event.lua").write_text(
            'function answer(ctx, seen)\n'
            '  if seen.input.text == "from sender" then return { change = { text = "changed by lua" } } end\n'
            'end\n')
        (hooks / "pi.events:notecheck.json.json").write_text(json.dumps(
            [{"when": {"input": "from sender"}, "then": {"tell": "json heard"}}]))
        sender = home / "pi/extensions/sender.js"
        sender.write_text(
            'import { writeFileSync } from "node:fs";\n'
            'export default (pi) => {\n'
            '  pi.on("before_agent_start", async () => {\n'
            '    const event = { text: "from sender" };\n'
            '    pi.events.emit("notecheck.event", event);\n'
            '    const plugin = { text: "from sender" };\n'
            '    pi.events.emit("notecheck.plugin", plugin);\n'
            '    const json = { text: "from sender" };\n'
            '    pi.events.emit("notecheck.json", json);\n'
            '    writeFileSync(process.env.HOME + "/sender.json", JSON.stringify({ event: event.text, plugin: plugin.text, json: json.text }));\n'
            '  });\n'
            '};\n')
        got, seen = play(agent, env, home, work, [], "#quiet go")
        assert got.returncode == 0 and "done" in got.stdout, (got, seen)
        sent = json.loads((home / "sender.json").read_text())
        assert sent == {"event": "changed by lua", "plugin": "changed by plugin", "json": "from sender"}, (sent, got)
        rows = heard("pi.events:notecheck.event")
        assert rows and rows[-1]["input"] == {"text": "from sender"} and rows[-1]["folder"] == str(work), rows
        assert heard("pi.events:notecheck.plugin") and heard("pi.events:notecheck.json"), (log.read_text(), got)
        traces = [json.loads(l) for f in (d.home / "traces").glob("*.jsonl") for l in f.read_text().splitlines()]
        assert any(l.get("call") == "answer pi.events:notecheck.json" for l in traces), ("the JSON file answered", traces[-5:])
        print("ok pi: pi.events reached a Lua file, a JSON file and a plugin answer, and a change reached the sender")
        return
    sender = home / "config/opencode/plugins/sender/index.js"
    sender.parent.mkdir(parents=True)
    sender.write_text(
        'export default {\n'
        '  id: "sender",\n'
        '  async setup(ctx) {\n'
        '    const rpc = await ctx.rpc.register({\n'
        '      id: "sender",\n'
        '      methods: {},\n'
        '      events: { ping: { schema: { type: "object", properties: { text: { type: "string" } } } } },\n'
        '    }, {});\n'
        '    await ctx.session.hook("prompt", async () => rpc.events.emit("ping", { text: "from sender" }));\n'
        '  },\n'
        '};\n')
    got, seen = play(agent, env, home, work, [], "#quiet go", over=lambda: len(heard("opencode.rpc:sender.ping")) > 0)
    rows = heard("opencode.rpc:sender.ping")
    assert rows and rows[-1]["input"] == {"text": "from sender"} and rows[-1]["folder"] == str(work), (
        got, rows, log.read_text() if log.exists() else "")
    print("ok opencode: an rpc event from another plugin reached the plugin answer")


class OpenCode:
    """One server with the providers one and two, and a session for each case."""
    def __init__(self, env, home, work, providers):
        model = {"capabilities": {"tools": True, "input": ["text"], "output": ["text"]}, "limit": {"context": 32768, "output": 4096}}
        (home / "config/opencode/opencode.json").write_text(json.dumps({
            "model": "one/bad", "update": "disable", "compaction": {"auto": False},
            "providers": {name: {"name": name, "package": "@opencode/ai/providers/openai-compatible", "settings": {"baseURL": providers.url(name), "apiKey": f"key-{name}"},
                                 "models": {"bad": model, "good": model}} for name in ("one", "two")}}))
        env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
        self.home, self.work, self.said = home, work, ""
        self.server = Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0", "--print-logs"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=open(home / "opencode.err", "wb"), start_new_session=True)
        self.url = first_line(self.server, r"listening on (http:\S+)\n")

    def ask(self, path, body):
        head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
        with urllib.request.urlopen(urllib.request.Request(self.url + path, json.dumps(body).encode(), head), timeout=30) as got: return json.loads(got.read() or "null")

    def fresh(self): self.sid = self.ask("/api/session", {"location": {"directory": str(self.work)}})["data"]["id"]
    def prompt(self, text): self.ask(f"/api/session/{self.sid}/prompt", {"text": text})
    def choose(self, provider, model): self.ask(f"/api/session/{self.sid}/model", {"model": {"providerID": provider, "id": model}})

    def log(self):
        return "".join(f.read_text(errors="replace") for f in [self.home / "opencode.err", *self.home.rglob("*.log")])

    def close(self):
        os.killpg(self.server.pid, signal.SIGKILL)
        self.server.wait()


class PiRpc:
    """The same in Pi, a process for each case."""
    def __init__(self, env, home, work, providers):
        (home / "pi/models.json").write_text(json.dumps({"providers": {
            name: {"baseUrl": providers.url(name), "api": "openai-completions", "apiKey": f"key-{name}", "models": [{"id": "bad"}, {"id": "good"}]} for name in ("one", "two")}}))
        (home / "pi/settings.json").write_text(json.dumps({"defaultProvider": "one", "defaultModel": "bad", "defaultThinkingLevel": "off",
                                                           "compaction": {"enabled": False}, "retry": {"enabled": True, "maxRetries": 3, "baseDelayMs": 10}}))
        self.env, self.work, self.out, self.p = env, work, home / "pi.out", None

    def fresh(self):
        self.close()
        self.p = Popen(["pi", "--mode", "rpc", "--no-session"], cwd=self.work, env=self.env, stdin=PIPE, stdout=open(self.out, "wb"), stderr=STDOUT)

    def send(self, **command):
        self.p.stdin.write((json.dumps(command) + "\n").encode())
        self.p.stdin.flush()

    def prompt(self, text): self.send(type="prompt", message=text)
    def choose(self, provider, model): self.send(type="set_model", provider=provider, modelId=model)
    def log(self): return self.out.read_text(errors="replace")

    def close(self):
        if self.p:
            self.p.kill()
            self.p.wait()


def failover(agent, tmp):
    """A plugin's on_error puts a session on another provider, which gets the same prompt with its own key."""
    if agent not in ("opencode", "pi"): return
    home, work, d, env = settle(tmp, Home)
    shutil.copytree(Path(__file__).parent / "fixtures/failover", home / "failover", ignore=shutil.ignore_patterns("build"))
    assert (got := cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(home / "failover"))).returncode == 0, got
    assert (got := cli(str(home / "failover/build/failover"), env, "install", agent)).returncode == 0, got
    shared = d.home / "shared"
    shared.mkdir(parents=True, exist_ok=True)
    providers = Providers()
    it = (OpenCode if agent == "opencode" else PiRpc)(env, home, work, providers)

    def heard():
        file = shared / "failover-heard.json"
        return [json.loads(line) for line in json.loads(file.read_text()).splitlines()] if file.exists() else []

    def tried(): return [[s["input"][k] for k in ("provider", "id", "attempt")] for s in heard()]

    def case(answers, answer):
        (shared / "failover-heard.json").unlink(missing_ok=True)
        (shared / "failover-answers.json").write_text(json.dumps({model: {"model": to} for model, to in answers.items()}))
        providers.asked.clear()
        providers.answer = answer
        it.fresh()

    def reaches(*models, quiet=1.0):
        """These models are asked in this order, and no other after them."""
        end = time.time() + 30
        while len(providers.asked) < len(models) and time.time() < end: time.sleep(0.02)
        time.sleep(quiet)
        assert providers.models() == list(models), (agent, providers.models(), models, heard(), it.log()[-3000:])

    def one_fails(status): return lambda provider, body: status if provider == "one" else "done"

    try:
        for status in 503, 401:
            case({"one/bad": "two/good"}, one_fails(status))
            it.prompt("say something")
            # Pi does not try again after a 401; it is on the other model for what comes next.
            stays = agent == "pi" and status == 401
            reaches("one/bad", *([] if stays else ["two/good"]))
            assert tried() == [["one", "bad", 1]] and heard()[0]["result"] and heard()[0]["session"], heard()
            it.prompt("and more")
            reaches("one/bad", *(["two/good"] if stays else ["two/good", "two/good"]))
            first, second = providers.asked[:2]
            assert (first["key"], second["key"]) == ("Bearer key-one", "Bearer key-two"), providers.asked
            # OpenCode's system prompt names the model.
            said = [[m for m in asked["messages"] if m["role"] != "system"] for asked in (first, second)]
            if not stays: assert said[0] == said[1], said
        print(f"ok {agent}: after a 503 and a 401 the other provider has the prompt, with its own key, and keeps the session")

        (work / "ran").unlink(missing_ok=True)
        case({"one/bad": "two/good"}, lambda provider, body: "done" if provider == "two" else 503 if any(m["role"] == "tool" for m in body["messages"]) else step(agent, "echo once >> ran"))
        it.prompt("use a tool")
        reaches("one/bad", "one/bad", "two/good")
        assert (work / "ran").read_text() == "once\n" and [m["role"] for m in providers.asked[2]["messages"]].count("tool") == 1, providers.asked
        print(f"ok {agent}: a tool that had run does not run again, and the other provider has its result")

        case({"one/bad": "one/good"}, lambda provider, body: 503 if body["model"] == "bad" else "done")
        it.prompt("go")
        reaches("one/bad", "one/good")

        case({"one/bad": "two/nowhere"}, lambda provider, body: 503 if len(providers.asked) == 1 else "done")
        it.prompt("go")
        reaches("one/bad", "one/bad")
        assert "there is no model two/nowhere" in it.log(), it.log()[-3000:]
        print(f"ok {agent}: another model of the same provider works, and an unknown one is logged and left to the agent")

        case({"one/bad": "two/good", "two/good": "one/bad"}, lambda provider, body: 401 if agent == "opencode" else 503)
        it.prompt("go")
        if agent == "opencode":
            reaches("one/bad", "two/good", quiet=4)
            assert "one/bad already failed in this call" in it.log() and tried() == [["one", "bad", 1], ["two", "good", 2]], (tried(), it.log()[-3000:])
        else:
            reaches("one/bad", "two/good", "one/bad", "two/good", quiet=2)
            assert [t[2] for t in tried()] == [1, 2, 3, 4], tried()
        print(f"ok {agent}: two providers that both fail come to an end")

        def chosen(provider, body):
            if provider == "two" or body["model"] == "good": return "done"
            it.choose("one", "good")
            time.sleep(0.5)
            return 503

        case({"one/bad": "two/good"}, chosen)
        it.prompt("go")
        reaches("one/bad", "one/good")
        print(f"ok {agent}: a model that the person chose meanwhile stays")
    finally: it.close()



WORKING = """pub fn work() needs { daemon.Job, tack.Agent, tack.Shared } fails { tack.Refused } {
    let _ = daemon.Job.work()?
    tack.Shared.set("work", std.json.Value.parse(all("s")) ?? .Null)?
    while true { daemon.Job.sleep(60.0)? }
}
"""
BEGIN = """/// Begin the work
@derive(tack.WriteTool)
pub fn begin() -> str needs { daemon.Works } fails { tack.Refused } {
    daemon.Works.start(daemon.Work { name: "w", kind: "k", folder: "", session: "", input: .Null })?
    "begun"
}
"""


def reading(agent, tmp):
    """A plugin whose manifest says read asks the agent about itself, over its program's own pipe."""
    home, work, d, env = settle(tmp, Home)
    fixtures = Path(__file__).parent / "fixtures"

    def built(name, powers):
        folder = home / name / "asker"
        shutil.copytree(fixtures / "asker", folder, ignore=shutil.ignore_patterns("build"))
        (folder / "manifest.json").write_text(json.dumps({"about": "Asks.", **powers}))
        got = cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(folder))
        return got, str(folder / "build/asker")

    got, _ = built("wrong", {"agent": ["switch"]})
    assert got.returncode == 1 and 'a plugin can only have "read" under "agent"' in got.stderr, got
    (got, may), (_, may_not) = built("may", {"agent": ["read"]}), built("may-not", {})
    assert got.returncode == 0, got
    got = cli(may, env, "install", agent)
    assert got.returncode == 0 and "asker can read the agent's conversation, models, tools and skills" in got.stdout, got
    shared, providers = d.home / "shared", Providers()

    def told():
        """The messages of the last request, without the agent's own long one."""
        return json.dumps([m for m in providers.asked[-1]["messages"] if m["role"] != "system"]) if providers.asked else ""

    def kept(name):
        # A file holds the JSON that the plugin gave.
        file = shared / f"asker-{name}.json"
        assert file.exists(), (name, told(), sorted(f.name for f in shared.glob("*")), lines(d.home))
        return json.loads(file.read_text())

    def unheard():
        """Work in the background has the permission, but no agent that waits for it."""
        folder = Path(may).parents[1]
        (folder / "work.blood").write_text(WORKING)
        (folder / "begin.tool.blood").write_text(BEGIN)
        got = cli(TACK, dict(os.environ, TACK_HOME=str(home / "tack-build")), "build", str(folder))
        assert got.returncode == 0, got
        try:
            assert (got := cli(may, env, "begin")).returncode == 0, got
            end = time.time() + 20
            while not (shared / "asker-work.json").exists() and time.time() < end: time.sleep(0.05)
            said = kept("work")
            assert said.pop("can") == [] and set(said.values()) == {"unsupported"}, said
        finally:
            # Only the programs of this test's own folder.
            run(["pkill", "-9", "-f", f"^{re.escape(str(home))}/"])
            run(["pkill", "-9", "-f", f"^{re.escape(str(d.home))}/"])
        print("ok work in the background cannot ask")

    if agent in ("claude", "codex"):
        assert f"{agent} does not answer plugins" in got.stdout, got
        hooked = run([may, "hook", agent, "PreToolUse"], env=env, cwd=work, input=json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}, "session_id": "s", "cwd": str(work)}), capture_output=True, text=True, timeout=30)
        said = kept("before-s")
        assert said.pop("can") == [] and set(said.values()) == {"unsupported"}, (hooked, said)
        print(f"ok {agent}: refuses each question as unsupported")
        if agent == "claude": unheard()
        return

    skill = home / ("config/opencode/skills" if agent == "opencode" else "pi/skills") / "greet/SKILL.md"
    skill.parent.mkdir(parents=True)
    skill.write_text("---\nname: greet\ndescription: How to greet\n---\nSay hello twice.\n")
    ours = home / ("config/opencode" if agent == "opencode" else "pi/extensions")
    look = lambda *ids: ({"name": "execute", "input": {"code": f"return Promise.all({json.dumps(ids)}.map(async (id) => JSON.parse(await tools.asker.look({{ id }})).session))"}}
                         if agent == "opencode" else [{"name": "asker_look", "input": {"id": i}} for i in ids])

    def session():
        if agent == "opencode": return it.sid
        for _ in range(100):
            if got := re.findall(r'"sessionId":"([^"]+)"', it.log()): return got[-1]
            time.sleep(0.1)
        raise AssertionError(it.log())

    def turned(text, call=None, wait=30):
        """One prompt, answered with this call and then a text."""
        before = len(providers.asked)
        providers.answer = lambda provider, body: call if call and len(providers.asked) == before + 1 else "done"
        it.prompt(text)
        end = time.time() + wait
        while len(providers.asked) < before + (2 if call else 1) and time.time() < end: time.sleep(0.02)
        # What a hook tells can have the agent ask once more.
        assert len(providers.asked) >= before + (2 if call else 1), (len(providers.asked) - before, told(), it.log()[-3000:])
        time.sleep(0.5)

    def started():
        made = (OpenCode if agent == "opencode" else PiRpc)(env, home, work, providers)
        made.fresh()
        if agent == "pi": made.send(type="get_state")
        return made

    it = started()
    try:
        sid = session()
        turned("say something")
        turned("look around", look(sid, "ses_other"))
        said = kept(f"before-{sid}")
        names = ["messages", "models", "session", "skills", "tools"]
        assert sorted(said["can"]) == names, said
        s = said["session"]
        assert (s["id"], s["folder"], s["provider"], s["model"]) == (sid, str(work), "one", "bad") and s["tokens"]["output"] == 1 and s["mark"], s
        assert {"one/bad", "two/good"} <= {f"{m['provider']}/{m['id']}" for m in said["models"]} and all(m["context"] > 0 for m in said["models"]), said
        talk = [(m["kind"], m["text"]) for m in said["messages"] if m["kind"] in ("user", "assistant")]
        assert talk[:3] == [("user", "say something"), ("assistant", "done"), ("user", "look around")], talk
        assert [c["tool"] for m in said["messages"] for c in m["calls"]][:1] == ["execute" if agent == "opencode" else "asker_look"], said
        assert said["tools"] and all(t["name"] for t in said["tools"]), said
        greet, = [k for k in said["skills"] if k["name"] == "greet"]
        assert greet["description"] == "How to greet" and "Say hello twice." in greet["text"] and greet["path"].endswith("greet/SKILL.md"), greet
        assert said["other"] == "agent_gone", said
        # Two tools at once, one asking for this session and one for a session that is not there.
        results = [m["content"] for m in providers.asked[-1]["messages"] if m["role"] == "tool"]
        mine, other = json.loads(results[0]) if agent == "opencode" else [json.loads(text)["session"] for text in results]
        assert mine["id"] == sid and other == "agent_gone", results
        assert "5 agent_gone " in told(), told()[-2000:]
        print(f"ok {agent}: a hook and two tools at once have each answer, and a session that is not there is agent_gone")

        if (shared / "asker-models.json").exists():
            early = kept("models")
            assert early.pop("can") == [] and set(early.values()) == {"unsupported"}, early
            print(f"ok {agent}: on_models cannot ask")

        steps = [r for r in lines(d.home) if r["step"] == "agent" and r["call"].startswith("before")]
        counts = [r["output"] for r in steps if r["about"] == f"messages {sid}"]
        assert int(counts[-1]) == len(said["messages"]), (counts, said)
        assert {r["about"] for r in steps} == {"can", "models", "tools", "skills", f"session {sid}", "session ses_other", f"messages {sid}"}, steps

        if agent == "opencode":
            first = sid
            it.fresh()
            second = it.sid
            waiting, start = Barrier(2), len(providers.asked)

            def both(provider, body):
                # Each session's first request waits for the other's.
                if len(providers.asked) > start + 2: return "done"
                waiting.wait(20)
                return look("x")

            providers.answer = both
            for name in first, second: (shared / f"asker-before-{name}.json").unlink(missing_ok=True)
            it.prompt("for the second")
            it.sid = first
            it.prompt("for the first")
            end = time.time() + 30
            while not all((shared / f"asker-before-{name}.json").exists() for name in (first, second)) and time.time() < end: time.sleep(0.05)
            for name, own, other in (first, "for the first", "for the second"), (second, "for the second", "for the first"):
                got = kept(f"before-{name}")
                texts = [m["text"] for m in got["messages"]]
                assert got["session"]["id"] == name and own in texts and other not in texts, got
            time.sleep(1)
            print("ok opencode: two sessions at once each have their own answers")
    finally: it.close()

    asked = len(providers.asked)
    again = cli(may, env, "replay", "--json")
    rows = [json.loads(line) for line in again.stdout.splitlines()]
    own = [r for r in rows if r["call"].startswith("before")]
    assert own and len(providers.asked) == asked, [list(r) for r in rows]
    assert not any(r["changed"] for r in own), [{k: str(v)[:300] for k, v in r.items()} for r in own]
    assert "the agent, for messages" in json.dumps(own[0]), own[0]
    print(f"ok {agent}: with the agent closed, a replay answers from the recording")

    # Our side in the agent refuses too, when the program would ask and the manifest it was installed with says otherwise.
    script = ours / ("plugins/asker/index.js" if agent == "opencode" else "asker/index.js")
    whole = script.read_text()
    assert 'const MAY = ["read"];' in whole, whole[:600]
    (shared / f"asker-before-{sid}.json").unlink(missing_ok=True)
    for name, text in ("our side", whole.replace('const MAY = ["read"];', 'const MAY = ["other"];')), ("the program", None):
        if text: script.write_text(text)
        else: assert (got := cli(may_not, env, "install", agent)).returncode == 0 and "can read" not in got.stdout, got
        it = started()
        try:
            sid = session()
            turned("look", look(sid))
            said = kept(f"before-{sid}")
            assert said.pop("can") == [] and set(said.values()) == {"not_allowed"}, (name, said)
        finally: it.close()
    print(f"ok {agent}: without read, both the program and our side in the agent refuse")

    # A program that breaks the rules. Our side waits three seconds here, not a minute.
    odd = home / "odd"
    odd.mkdir()
    shutil.copy(may, odd / "asker")
    (odd / "broken.py").write_text(f"#!{sys.executable}\n" + (fixtures / "broken.py").read_text())
    (odd / "broken.py").chmod(0o755)
    text, changed = re.subn(r"const PROGRAM = .*", lambda _: f"const PROGRAM = {json.dumps(str(odd / 'broken.py'))};", whole)
    assert changed == 1 and "timeout: 60_000" in text
    script.write_text(text.replace("timeout: 60_000", "timeout: 3_000"))
    for how in "malformed", "unknown", "late", "silent", "dies":
        (odd / "broken.txt").write_text(how)
        it = started()
        try:
            turned("look", look(session()))
            answers = told()
            if how in ("malformed", "silent", "dies"): assert "its hook failed, so this call is refused" in answers, (how, answers)
            if how == "unknown": assert "not_allowed not_allowed not_allowed" in answers, answers
            if how == "late": assert "in time" in answers and (odd / "late.txt").read_text() == "''", answers
            (odd / "broken.txt").write_text("")
            turned("go on")
        finally: it.close()
    print(f"ok {agent}: a program that asks nonsense or too late, stays silent or dies does not hold up the agent")


for agent in names:
    for gate in check, follow, strict, hear, widen, typing, patient, shells, toolmodels, commands, subagents, elsewhere, life, extensions, failover, reading:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp: gate(agent, tmp)
