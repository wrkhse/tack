"""What a plugin's file names and manifest must say, and hooks of one kind that run one after another.

    python3 cli/tests/layout.py <folder from build.sh>, with blood on PATH
"""
import json, os, shutil, sys, tempfile
from pathlib import Path
from subprocess import run

OUT = Path(sys.argv[1]).resolve()
GUARD = Path(__file__).resolve().parents[2] / "lib/tests/fixtures/guard"
RULES = (GUARD / "rules.tool.blood").read_text()
TOOL = "namespace guard\n\n/// Say it\n@derive(tack.ReadTool)\npub fn watch() -> str { \"\" }\n"
COMMAND = '(seen.input.get("command") ?? .Null).as_str() ?? ""'
SEES = "tack.Verdict { tell: \"%s sees ${" + COMMAND + "}\" }"


def hook(name, says): return f"namespace guard\n\npub fn {name}(seen: tack.Hook) -> tack.Verdict {'fails { tack.Refused } ' if 'fail ' in says else ''}{{\n    {says}\n}}\n"


def build(files):
    """The guard with these files added, or taken away when None."""
    at = tmp / "guard"
    shutil.rmtree(at, ignore_errors=True)
    shutil.copytree(GUARD, at, ignore=shutil.ignore_patterns("build"))
    for name, text in files.items():
        (at / name).parent.mkdir(exist_ok=True)
        if text is None: (at / name).unlink()
        else: (at / name).write_text(text)
    return at / "build/guard", run([OUT / "tack", "build", at], env=env, capture_output=True, text=True)


def refused(name, files, *wants):
    _, got = build(files)
    assert got.returncode == 1 and all(w in got.stderr for w in wants), (name, got.stderr)
    print(f"ok refused: {name}\n{got.stderr.strip()}")


def claude(program, command):
    """What Claude Code is told when it is about to run this."""
    given = {"session_id": "s", "transcript_path": "/dev/null", "cwd": str(tmp), "permission_mode": "default", "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": command}, "tool_use_id": command}
    got = run([program, "hook", "claude", "PreToolUse"], input=json.dumps(given), env=env, cwd=tmp, capture_output=True, text=True)
    assert got.returncode == 0, got
    return json.loads(got.stdout or "{}")


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp).resolve()
    env = dict(os.environ, HOME=str(tmp), TACK_HOME=str(tmp / "home"), XDG_CONFIG_HOME=str(tmp / "config"))
    program, got = build({})
    assert got.returncode == 0, got
    def said(*args): return run([program, *args], env=env, cwd=tmp, capture_output=True, text=True).stdout
    assert said("rules") == "no-force-push\n" and said("command", "review") == "Review the current changes." and "Asks before a force push." in said("--help")
    own = claude(program, "git push --force")["hookSpecificOutput"]
    assert (own["permissionDecision"], own["permissionDecisionReason"]) == ("deny", "Ask before a force push."), own
    assert claude(program, "git push") == {}
    print("ok a tool, a command, a hook and a rule in Lua, each in its file")

    refused("a wrong ending", {"watch.tol.blood": TOOL}, "watch.tol.blood: a file ends in .tool.blood")
    refused("a wrong hook", {"befor.hook.blood": hook("on_befor", "tack.Verdict {}")}, "befor.hook.blood: there is no hook befor, only before, after")
    refused("a tool in a file for other code", {"more.blood": TOOL}, "more.blood has 1 of a tool; each is alone in NAME.tool.blood")
    refused("two tools in one file", {"rules.tool.blood": RULES + TOOL.split("\n", 1)[1]}, "rules.tool.blood has 2 of a tool")
    refused("a tool under another's name", {"rules.tool.blood": None, "list.tool.blood": RULES}, "ReadTool_for_list")
    refused("a tool's file without one", {"watch.tool.blood": "namespace guard\n"}, "watch.tool.blood has 0 of a tool")
    refused("a hook's file without it", {"before.hook.blood": hook("before", "tack.Verdict {}")}, "before.hook.blood has 0 of a hook; each is alone in WHEN.hook.blood, as on_WHEN")
    refused("a named hook under another name", {"no_rm.before.hook.blood": hook("no_mv", "tack.Verdict {}")}, "no_rm")
    refused("one name twice", {"a/watch.tool.blood": TOOL, "b/watch.tool.blood": TOOL}, "a/watch.tool.blood", "b/watch.tool.blood")
    refused("another namespace", {"a/watch.tool.blood": TOOL.replace("namespace guard", "namespace guard.a")}, "did you mean guard.a.ReadTool_for_watch?")
    bare = TOOL.split("\n\n", 1)[1]
    refused("a mistake in a file without a namespace, by its own line", {"a/watch.tool.blood": "// More.\n\n" + bare.replace('""', "nope")}, "guard/a/watch.tool.blood:5:25", "nope")
    refused("a hook that fails without saying so, by its own line", {"no_rm.before.hook.blood": hook("no_rm", 'seen.shell()?\n    tack.Verdict {}')}, "guard/no_rm.before.hook.blood:4:", "fails")
    refused("an unknown field", {"manifest.json": '{ "about": "x", "script": {} }'}, "manifest.json:1:", "script")
    refused("no purpose", {"manifest.json": "{}"}, "manifest.json:1:", "about")
    refused("an unknown language", {"manifest.json": '{ "about": "x", "scripts": { "tools": ["lua", "ruby"] } }'}, "ruby")
    refused("a script that the manifest does not name", {"tools/more.js": ""}, "tools/more.js: manifest.json has no js in tools")
    refused("a folder that the manifest does not name", {"rules.tool.blood": RULES.replace("scripts.tools", "scripts.tool")}, "scripts.tool")

    program, got = build({
        "before.hook.blood": None,
        "20_x/looks.before.hook.blood": hook("looks", SEES % "looks"),
        "10_x/use_bun.before.hook.blood": hook("use_bun", 'tack.Verdict { change: std.json.Value.parse("{\\"command\\":\\"bun test\\"}") ?? .Null, tell: "bun, not npm" }'),
        "30_x/breaks.before.hook.blood": hook("breaks", 'if seen.call.contains("oops") { fail tack.refuse("broke", "it broke") } else { tack.Verdict {} }'),
        "40_x/no_rm.before.hook.blood": hook("no_rm", 'tack.Verdict { allow: true, refuse: if seen.call.contains("rm") { "no: ${' + COMMAND + '}" } else { "" }, stop: seen.call.contains("stop") }'),
        "50_x/last.before.hook.blood": hook("last", SEES % "last"),
    })
    assert got.returncode == 0, got
    said = claude(program, "npm test")
    own = said["hookSpecificOutput"]
    assert own["additionalContext"].split("\n\n") == ["bun, not npm", "looks sees bun test", "last sees bun test"], said
    assert own["updatedInput"]["command"] == "bun test" and own["permissionDecision"] == "allow" and "systemMessage" not in said, said
    print("ok each hook sees what the one before changed, in the order of their files")
    said = claude(program, "oops")
    own = said["hookSpecificOutput"]
    assert (own["permissionDecision"], own["permissionDecisionReason"]) == ("deny", "guard: broke it broke") and "last" not in json.dumps(said), said
    own = claude(program, "rm x")["hookSpecificOutput"]
    assert (own["permissionDecision"], own["permissionDecisionReason"]) == ("deny", "no: bun test") and "last" not in own.get("additionalContext", ""), own
    said = claude(program, "stop")
    assert said["continue"] is False and "last" not in json.dumps(said), said
    print("ok none runs after a refusal, a failure or a stop")
