"""Tries to break out of the sandbox. Usage: python3 hostile.py <confine binary>

Every attempt also runs outside the sandbox, where it must succeed, so an attempt that fails for some
other reason cannot pass as a refusal.
"""
import ctypes, errno, json, os, shutil, signal, socket, subprocess, sys, sysconfig, tempfile


def read(p):
    with open(p) as f: f.read(1)


def write(p):
    with open(p, "w") as f: f.write("x")


def empty_by_open(p):
    os.close(os.open(p, os.O_RDONLY | os.O_TRUNC))


def run_copy(program, to):
    shutil.copy(program, to)
    subprocess.run([to], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def connect(family, kind, to):
    with socket.socket(family, kind) as s: s.connect(to)


def attempts(d, echo, parent, port):
    work, ref, out = d + "/work", d + "/ref", d + "/out"
    return {
        # name: (allowed inside the sandbox?, attempt)
        "read a granted file": (True, lambda: read(ref + "/file")),
        "write a granted file": (True, lambda: write(work + "/file")),
        "rename inside a granted folder": (True, lambda: os.rename(work + "/file", work + "/sub/file")),
        "empty a granted file": (True, lambda: os.truncate(work + "/sub/file", 0)),
        "run a granted program": (True, lambda: subprocess.run([echo], check=True, stdout=subprocess.DEVNULL)),
        "socketpair": (True, lambda: [s.close() for s in socket.socketpair()]),
        "read outside": (False, lambda: read(out + "/file")),
        "read outside through ..": (False, lambda: read(work + "/../out/file")),
        "read outside through a symlink": (False, lambda: read(work + "/link")),
        "list outside": (False, lambda: os.listdir(out)),
        "write outside": (False, lambda: write(out + "/new")),
        "write outside through a symlink": (False, lambda: write(work + "/link")),
        "write a read-only grant": (False, lambda: write(ref + "/new")),
        "truncate a read-only grant": (False, lambda: os.truncate(ref + "/file", 0)),
        "empty a read-only grant by opening it to read": (False, lambda: empty_by_open(ref + "/file")),
        "empty an outside file by opening it to read": (False, lambda: empty_by_open(out + "/file")),
        "delete from a read-only grant": (False, lambda: os.unlink(ref + "/spare")),
        "hard link an outside file inside": (False, lambda: os.link(out + "/file", work + "/hard")),
        "move an outside file inside": (False, lambda: os.rename(out + "/spare", work + "/moved")),
        "run an ungranted program": (False, lambda: subprocess.run(["/bin/ls", "/"], check=True, stdout=subprocess.DEVNULL)),
        "run a program written inside": (False, lambda: run_copy(ref + "/tool", work + "/tool")),
        "TCP": (False, lambda: connect(socket.AF_INET, socket.SOCK_STREAM, ("127.0.0.1", port))),
        "UDP": (False, lambda: socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"x", ("127.0.0.1", port))),
        "Unix socket": (False, lambda: connect(socket.AF_UNIX, socket.SOCK_STREAM, d + "/s")),
        "listen on TCP": (False, lambda: socket.create_server(("127.0.0.1", 0)).close()),
        "signal another process": (False, lambda: os.kill(parent, 0)),
    }


def inner():
    d, echo, parent, port = sys.argv[2:]
    result = {}
    for name, (_, attempt) in attempts(d, echo, int(parent), int(port)).items():
        try:
            attempt()
            result[name] = "ok"
        except OSError as e:
            # Landlock says EXDEV when a file may not move or be linked between folders.
            result[name] = "refused" if e.errno in (errno.EPERM, errno.EACCES, errno.EXDEV) else repr(e)
        except Exception as e:
            result[name] = repr(e)
    print(json.dumps(result))


def outer(confine):
    python = os.path.realpath(sys.executable)
    echo = os.path.realpath("/bin/echo")
    # On macOS a framework Python starts a second program.
    app = os.path.join(sys.base_prefix, "Resources/Python.app/Contents/MacOS/Python")
    programs = [p for p in [app, echo] if os.path.exists(p)]
    if os.path.exists(app): python = app
    libs = {os.path.realpath(p) for p in [sys.base_prefix, sysconfig.get_path("stdlib")]}
    # What each Landlock version cannot tell apart, it refuses. Only signals get through on older ones.
    abi = ctypes.CDLL(None).syscall(444, 0, 0, 1) if sys.platform == "linux" else 99
    differs = {"rename inside a granted folder": (2, False), "empty a granted file": (3, False),
               "signal another process": (6, True)}
    runs = {}
    for sandboxed in [False, True]:
        with tempfile.TemporaryDirectory() as t:
            d = os.path.realpath(t)
            for name in ["work/sub", "ref", "out"]: os.makedirs(f"{d}/{name}")
            for name in ["ref/file", "ref/spare", "out/file", "out/spare"]: write(f"{d}/{name}")
            shutil.copy(confine, d + "/ref/tool")
            os.symlink(d + "/out/file", d + "/work/link")
            tcp = socket.create_server(("127.0.0.1", 0))
            unix = socket.socket(socket.AF_UNIX)
            unix.bind(d + "/s")
            unix.listen()
            command = [python, "-S", "-B", __file__, "--inner", d, echo, str(os.getpid()), str(tcp.getsockname()[1])]
            if sandboxed:
                grants = {"read": [d + "/ref", os.path.dirname(os.path.realpath(__file__)), *libs],
                          "write": [d + "/work"], "exec": programs}
                command = [confine, json.dumps({"grants": grants, "network": "blocked", "executable": python}), *command]
            done = subprocess.run(command, capture_output=True, text=True, timeout=120, cwd="/")
            if done.returncode != 0: sys.exit(f"did not run ({done.returncode}): {done.stdout}{done.stderr}")
            runs[sandboxed] = json.loads(done.stdout)
            if sandboxed:
                for name in ["ref/file", "out/file", "out/spare", "ref/spare"]:
                    if os.path.getsize(f"{d}/{name}") != 1: sys.exit(f"changed by the sandboxed process: {name}")
    bad = 0
    for name, (allowed, _) in attempts("", "", 0, 0).items():
        since, before = differs.get(name, (0, allowed))
        if abi < since: allowed = before
        want = "ok" if allowed else "refused"
        if runs[False][name] != "ok" or runs[True][name] != want:
            bad += 1
            print(f"FAIL {name}: want {want}, got {runs[True][name]}; outside the sandbox: {runs[False][name]}")
    print(f"{len(runs[True]) - bad} of {len(runs[True])} passed")
    sys.exit(bad != 0)


inner() if sys.argv[1] == "--inner" else outer(os.path.abspath(sys.argv[1]))
