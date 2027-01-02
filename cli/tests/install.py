"""A release, installed with nothing of ours on the machine, makes a plugin that runs.

    python3 cli/tests/install.py <folder from release.sh>, with blood on PATH
"""
import hashlib, os, shutil, sys, tempfile
from pathlib import Path
from subprocess import run

OUT = Path(sys.argv[1]).resolve()
SYSTEMS = "linux-arm64", "linux-x86_64", "macos-arm64", "macos-x86_64"
HERE = f"{'macos' if sys.platform == 'darwin' else 'linux'}-{'x86_64' if os.uname().machine == 'x86_64' else 'arm64'}"

sums = dict(reversed(line.split()) for line in (OUT / "SHA256SUMS").read_text().splitlines())
assert sorted(sums) == sorted([f"{n}-{s}.tar.gz" for n in ("tack", "files", "todos") for s in SYSTEMS] + ["install.sh", "NOTICES.txt"]), sums
assert sorted(p.name for p in OUT.iterdir()) == sorted([*sums, "SHA256SUMS"])
for name, sum in sums.items(): assert hashlib.sha256((OUT / name).read_bytes()).hexdigest() == sum, name
print("ok every file is there and is what its checksum says")

with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp).resolve()
    home, blood = tmp / "home", tmp / "blood"
    home.mkdir(); blood.mkdir()
    (blood / "blood").symlink_to(Path(shutil.which("blood")).resolve())

    def sh(line, path=f"{home}/.local/bin:{blood}:/usr/bin:/bin:/usr/sbin", source=OUT, **env):
        return run(["sh", "-c", line], cwd=tmp, env={"HOME": str(home), "PATH": path, "TACK_FROM": source.as_uri(), **env}, capture_output=True, text=True)

    def ok(got): assert got.returncode == 0, got; return got.stdout

    install = f"sh < '{OUT}/install.sh'"
    said = ok(sh(install, path="/usr/bin:/bin:/usr/sbin"))
    assert "installed tack " in said and "to your PATH" in said and "install Blood" in said, said
    assert ok(sh(install)).count("\n") == 1, "again, over the one that is there"
    assert ok(sh("tack --version")).strip() in said
    ok(sh("tack new notes && tack build notes"))
    assert ok(sh("notes/build/notes hello --name Bo", path="/usr/bin:/bin")) == "hello Bo\n"
    print("ok tack installs, and makes a plugin that runs")

    bad = tmp / "bad"
    shutil.copytree(OUT, bad)
    with (bad / f"tack-{HERE}.tar.gz").open("ab") as f: f.write(b"x")
    got = sh(install, source=bad)
    assert got.returncode == 1 and "not what its checksum says" in got.stderr, got
    (bad / "SHA256SUMS").write_text("")
    assert sh(install, source=bad).returncode == 1
    assert sh(install, source=tmp / "none").returncode == 1
    ok(sh("tack --version"))
    assert sorted(os.listdir(home / ".local/share")) == ["tack"]
    print("ok a bad download changes nothing")

    (home / ".local/bin/tack").unlink()
    ok(sh(install, TACK_DIR="own/tack"))
    assert not (home / ".local/bin/tack").exists() and ok(sh("own/tack/tack --version")).strip() in said
    (tmp / "mine").mkdir()
    (home / ".local/bin/tack").write_text("mine")
    for env in {"TACK_DIR": "mine"}, {}: assert "move it away" in sh(install, **env).stderr
    assert (home / ".local/bin/tack").read_text() == "mine" and (tmp / "mine").is_dir()
    print("ok a repository can have its own tack, and nothing of the person's is replaced")

    ok(sh(f"tar -xzf '{OUT}/files-{HERE}.tar.gz' && echo hi > a.txt"))
    assert "hi" in ok(sh("./files read-text-file a.txt", path="/usr/bin:/bin"))
    print("ok a plugin from the release runs by itself")
