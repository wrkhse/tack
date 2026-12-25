"""Whether the system itself runs the daemon: `python3 test/service.py <folder from build.sh>`.

Registers a scratch home with this user's real launchd or systemd, and takes it away again.
"""
import os, re, shutil, signal, socket, sys, tempfile, time
from pathlib import Path
from subprocess import run

from checks import BIN, OUT

LINUX = sys.platform == "linux"


def daemon(label):
    """The process id the system gives for the daemon, or 0."""
    if LINUX: said = run(["systemctl", "--user", "show", "-p", "MainPID", label + ".service"], capture_output=True, text=True).stdout
    else: said = run(["launchctl", "print", f"gui/{os.getuid()}/{label}"], capture_output=True, text=True).stdout
    found = re.search(r"(?:MainPID=|\bpid = )(\d+)", said)
    return int(found[1]) if found else 0


def seen_by(pid):
    if LINUX: return Path(f"/proc/{pid}/environ").read_text()
    return run(["ps", "eww", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout


def check(tmp):
    user = Path(tmp).resolve() / "a user"
    home, work = user / ".tack", user / "work"
    work.mkdir(parents=True)
    env = dict(os.environ, HOME=str(user), XDG_CONFIG_HOME=str(user / ".config"), TACK_HOME=str(home), AGENT_SECRET="leaked")
    if LINUX:
        # The real systemd reads the real folder, so only the home is scratch there.
        env["XDG_CONFIG_HOME"] = str(Path.home() / ".config")

    def tack(*args): return run([BIN, *args], env=env, cwd=work, capture_output=True, text=True, timeout=60)
    def write(name): return tack("call", "filesystem", "write-file", "--path", name, "--content", "hi")

    (home / "plugins").mkdir(parents=True)
    shutil.copy(OUT / "files.wasm", home / "plugins")
    assert "tack start" in write("early.md").stderr
    try:
        got = tack("install", "claude", "filesystem")
        assert got.returncode == 0, got
        files = [Path(f) for f in re.findall(r"wrote (.*tack-\d+\.\w+)", got.stdout)]
        assert len(files) == (2 if LINUX else 1) and all(f.exists() for f in files), got
        label = files[0].stem
        got = write("one.md")
        assert got.returncode == 0 and (work / "one.md").read_text() == "hi", got
        first = daemon(label)
        assert first and "TACK_HOME=" in seen_by(first) and "leaked" not in seen_by(first), seen_by(first)
        assert (home / "tack.sock").stat().st_mode & 0o777 == 0o600

        got = tack("serve")
        assert got.returncode == 1 and write("two.md").returncode == 0 and daemon(label) == first, got

        os.kill(first, signal.SIGSTOP)
        for _ in range(20):
            with socket.socket(socket.AF_UNIX) as s: s.connect(os.path.relpath(home / "tack.sock"))
        os.kill(first, signal.SIGCONT)
        time.sleep(0.5)
        assert daemon(label) == first, "clients that hung up ended the daemon"

        os.kill(first, signal.SIGKILL)
        began = time.monotonic()
        got = write("three.md")
        assert got.returncode == 0 and (work / "three.md").exists() and daemon(label) not in (0, first), got
        waited = time.monotonic() - began

        shutil.copy(OUT / "todos.wasm", home / "plugins")
        for _ in range(3):
            got = tack("start")
            assert got.returncode == 0, got
        got = tack("install", "claude", "todos")
        assert got.returncode == 0 and "wrote" in got.stdout and str(files[0]) not in got.stdout, got
    finally:
        got = tack("stop")
    assert got.returncode == 0 and not any(f.exists() for f in files) and not (home / "tack.sock").exists() and not daemon(label), got
    assert "tack start" in write("late.md").stderr and not (work / "late.md").exists()
    assert "nothing to stop" in tack("stop").stdout
    print(f"ok the system starts the daemon, without the caller's environment; {waited:.1f}s to come back after a kill; stopped")


with tempfile.TemporaryDirectory(dir="/tmp") as tmp: check(tmp)
