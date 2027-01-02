"""Another user's Tack home, with its tokens and settings, is not used. It needs two users, so it runs as root, best in a container.

    python3 lib/tests/owner.py <folder from build.sh>
"""
import os, sys, tempfile
from pathlib import Path
from subprocess import run

CHAUFFEUR = str(Path(sys.argv[1]).resolve() / "chauffeur")
OTHER, ME = 1234, 1000
with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp); tmp.chmod(0o755)
    mine = tmp / "mine"
    mine.mkdir(); os.chown(mine, ME, ME)
    for owner, mode, want in (OTHER, 0o755, False), (OTHER, 0o711, False), (OTHER, 0o705, False), (0, 0o777, False), (0, 0o755, True), (ME, 0o755, True):
        home = tmp / f"{owner}-{mode:o}"
        home.mkdir()
        os.chown(home, owner, owner)
        home.chmod(mode)
        got = run([CHAUFFEUR, "logs"], env={"PATH": os.environ["PATH"], "HOME": str(mine), "TACK_HOME": str(home)}, cwd=mine, user=ME, group=ME, extra_groups=[], capture_output=True, text=True)
        assert ("only you can open" not in got.stderr) == want, (owner, oct(mode), got)
print("ok only your own Tack home, or the system's, is used")
