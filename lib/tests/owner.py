"""Another user's Tack home cannot say which projects you trust. It needs two users, so it runs as root, best in a container.

    python3 lib/tests/owner.py <folder from build.sh>
"""
import json, os, sys, tempfile
from pathlib import Path
from subprocess import run

CHAUFFEUR = str(Path(sys.argv[1]).resolve() / "chauffeur")
OTHER, ME = 1234, 1000
with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp); tmp.chmod(0o755)
    work, mine = tmp / "work", tmp / "mine"
    (work / ".chauffeur/tools").mkdir(parents=True)
    (work / ".chauffeur/tools/a.lua").write_text('function tool_before() return "theirs" end')
    run(["git", "init", "-q", work], check=True)
    mine.mkdir(); os.chown(mine, ME, ME)
    asked = json.dumps({"cwd": str(work), "session_id": "s", "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "1", "tool_input": {"command": "ls"}})
    for owner, mode, want in (OTHER, 0o755, False), (OTHER, 0o711, False), (OTHER, 0o705, False), (0, 0o777, False), (0, 0o755, True), (ME, 0o755, True):
        home = tmp / f"{owner}-{mode:o}"
        home.mkdir()
        (home / "trusted").write_text(f"{work}\n")
        for at in home / "trusted", home: os.chown(at, owner, owner)
        home.chmod(mode)
        got = run([CHAUFFEUR, "hook", "claude", "before"], input=asked, env={"PATH": os.environ["PATH"], "HOME": str(mine), "TACK_HOME": str(home)}, cwd=work, user=ME, group=ME, extra_groups=[], capture_output=True, text=True)
        assert got.returncode == 0 and ("theirs" in got.stdout) == want, (owner, oct(mode), got)
print("ok only your own Tack home, or the system's, says which projects you trust")
