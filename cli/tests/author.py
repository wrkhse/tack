"""`tack new` and `tack build`, and plugins that reach past their workspace, which must not build.

    python3 cli/tests/author.py <folder from build.sh>, with blood on PATH
"""
import gzip, hashlib, json, os, re, shutil, sys, tarfile, tempfile
from pathlib import Path
from subprocess import PIPE, Popen, run

HERE = Path(__file__).resolve().parents[2]
OUT = Path(sys.argv[1]).resolve()
TACK = str(OUT / "tack")
RUN = "needs { tack.Workspace } fails { tack.Refused } {\n"
PEEK = "    let _ = std.sys.Fs.exists(\"/etc/passwd\") ?? false\n"
ATTEMPTS = {
    # name: (what replaces the first line of the plugin's first tool, what the compiler must say)
    "asks for the file system": (RUN.replace("Workspace }", "Workspace, std.sys.Fs }") + PEEK, "needs `std.sys.Fs`"),
    "uses it without asking": (RUN + PEEK, "needs `std.sys.Fs`"),
    "provides it to itself": (RUN + "    provide { std.sys.SystemFs } {\n    " + PEEK + "    }\n", "does not declare capability"),
    "hides it in a layer": (RUN + "    provide { Peek } { let _ = peek() }\n", "does not declare capability `.Fs`"),
}
LAYER = "\npub service Peeks { fn peek() -> bool }\nlayer Peek: Peeks needs { std.sys.Fs } { fn peek() -> bool { std.sys.Fs.exists(\"/etc/passwd\") ?? false } }\nfn peek() -> bool needs { Peeks } { Peeks.peek() }\n"
WORK = "\npub fn work() needs { daemon.Job, std.sys.Fs } fails { tack.Refused } {\n    daemon.Job.sleep(1.0)?\n" + PEEK + "}\n"


def tack(*args, cwd, **env): return run([TACK, *args], cwd=cwd, env=dict(os.environ, TACK_HOME=str(tmp / "home"), **env), capture_output=True, text=True)


def refused(got, why): assert got.returncode == 1 and why in got.stderr and not got.stdout, got


def arrows():
    """Each package of the core names only those below it, and no optional plugin names another. Blood refuses what is not named."""
    order = "tack", "core", "logs", "send", "broker", "mcp_server", "command"
    packages = {}
    for at in (HERE / "lib").rglob("package.blood"):
        name, *deps = re.findall(r'name: "(\w+)"', at.read_text())
        packages[name] = at.parent.relative_to(HERE / "lib"), deps
    for name, (at, deps) in packages.items():
        ours = [d for d in deps if d in packages]
        if name in order: wrong = [d for d in ours if d not in order[:order.index(name)]]
        else: wrong = [d for d in ours if d not in order and packages[d][0].parts[:2] != at.parts[:2]]
        assert not wrong, f"{at} names {wrong}"
    assert set(order) < set(packages), packages
    for at in *(HERE / "lib/core").rglob("*.blood"), *(HERE / "lib/modules").rglob("*.blood"):
        assert not re.search(r"daemon|\blua|screen", at.read_text(), re.I), f"{at} knows of an optional plugin"
    for at in HERE / "cli/build.blood", HERE / "cli/program.blood":
        assert not re.search(r"daemon|\blua|screen", at.read_text(), re.I), f"{at} knows of an optional plugin"


arrows()
print("ok the parts of Tack use each other in one direction, and the core knows no optional plugin")

with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp).resolve()
    env = {"HOME": str(tmp), "TACK_HOME": str(tmp / "home")}
    assert tack("new", "notes", cwd=tmp).returncode == 0
    notes, program = tmp / "notes", tmp / "notes/build/notes"
    assert sorted(os.listdir(notes)) == ["build", "hello.tool.blood", "manifest.json"]
    assert json.loads((notes / json.loads((notes / "manifest.json").read_text())["$schema"]).read_text())["required"] == ["about"], "an editor knows the manifest before the first build"

    def said(*args): return run([program, *args], cwd=tmp, env=env, capture_output=True, text=True).stdout
    got = tack("build", cwd=notes)
    assert got.returncode == 0 and "hello (reads)" in got.stdout and said("hello", "--name", "Bo") == "hello Bo\n", got
    print("ok a new plugin builds in an empty folder")

    (notes / "keep.tool.blood").write_text("namespace notes\n\n/// Keep a note\n@derive(tack.WriteTool)\npub fn keep(text: str) -> str " + RUN.replace("{\n", "{\n    tack.Workspace.write(\"note\", text)?\n    \"kept\"\n}\n"))
    got = tack("build", "notes", cwd=tmp)
    assert "keep (writes)" in got.stdout and said("keep", "--text", "x") == "kept\n" and (tmp / "note").read_text() == "x", got
    (notes / "keep.tool.blood").unlink()
    assert "keep" not in tack("build", "notes", cwd=tmp).stdout and "keep" not in said("--help")
    run(["git", "init", "-q"], cwd=notes, check=True)
    assert run(["git", "status", "--short"], cwd=notes, capture_output=True, text=True).stdout == "?? hello.tool.blood\n?? manifest.json\n"
    print("ok a file added, then removed; git sees only the author's")

    (notes / "one.tool.blood").write_text('namespace notes\n\n// @derive(tack.ReadTool) marks a tool.\n/// One\n    @derive(tack.ReadTool)\n    pub fn one() -> str { "@derive(tack.ReadTool)" }\n')
    (notes / "in").mkdir()
    (notes / "in/two.tool.blood").write_text('namespace notes\n\n/// Two\n@derive(tack.WriteTool) pub fn two() -> str { "2" }\n')
    shutil.rmtree(notes / "build")
    both = [Popen([TACK, "build", "notes"], cwd=tmp, env=dict(os.environ, **env), stdout=PIPE, stderr=PIPE, text=True) for _ in range(3)]
    for p in both:
        got, wrong = p.communicate()
        assert p.returncode == 0 and all(t in got for t in ("hello (reads)", "one (reads)", "two (writes)")), wrong
    (notes / "one.tool.blood").unlink()
    shutil.rmtree(notes / "in")
    print("ok every tool is found, however it is written, by three builds at once")

    theirs = tmp / "theirs"
    (theirs / "build").mkdir(parents=True)
    (theirs / "build/keep").write_text("mine")
    refused(tack("build", "theirs", cwd=tmp), "move it away")
    shutil.rmtree(theirs / "build")
    (theirs / "build").symlink_to(notes / "build")
    refused(tack("build", "theirs", cwd=tmp), "move it away")
    (theirs / "build").unlink()
    # A repository that brings a build folder of its own, as a pull can also do later, whose links lead to someone's documents.
    documents = tmp / "documents"
    (documents / "theirs").mkdir(parents=True)
    shutil.copy(notes / "manifest.json", theirs)
    shutil.copy(notes / "hello.tool.blood", theirs)
    links = ".work", ".work/theirs", ".work/theirsmain", ".work/lib/sdk", "theirs", "theirs.new", "manifest.schema.json"
    for link in links:
        (documents / "theirs/thesis.txt").write_text("thesis")
        at = theirs / "build" / link
        at.parent.mkdir(parents=True)
        (theirs / "build/.gitignore").write_text((notes / "build/.gitignore").read_text())
        at.symlink_to(documents / "theirs/thesis.txt" if link.startswith("theirs") else documents)
        assert tack("build", "theirs", cwd=tmp).returncode == 0, link
        assert os.listdir(documents) == ["theirs"] and os.listdir(documents / "theirs") == ["thesis.txt"] and (documents / "theirs/thesis.txt").read_text() == "thesis", link
        assert not (theirs / "build/theirs").is_symlink() and run([theirs / "build/theirs", "hello", "Bo"], env=env, capture_output=True).stdout == b"hello Bo\n"
        shutil.rmtree(theirs / "build")
    for mark in lambda at: at.symlink_to("/dev/zero"), os.mkfifo:
        (theirs / "build").mkdir()
        mark(theirs / "build/.gitignore")
        refused(run([TACK, "build", "theirs"], cwd=tmp, env=dict(os.environ, TACK_HOME=str(tmp / "home")), capture_output=True, text=True, timeout=10), "move it away")
        shutil.rmtree(theirs / "build")
    (theirs / "\x1b[31m.blood").mkdir()
    refused(got := tack("build", "theirs", cwd=tmp), "failed")
    assert "\x1b" not in got.stderr, got
    (theirs / "\x1b[31m.blood").rmdir()
    print("ok links in a repository's own build folder lead nowhere")
    refused(tack("new", "notes", cwd=tmp), "already there")
    for bad in "my-notes", "2do", "Notes": refused(tack("new", bad, cwd=tmp), "small letters")
    for bad in "tackle", "std", "jsonrpc", "core", "logs", "daemon", "daemon_part": refused(tack("new", bad, cwd=tmp), "taken")
    (tmp / "empty").mkdir()
    refused(tack("build", "empty", cwd=tmp), "manifest.json cannot be read")
    refused(tack("build", "notes", cwd=tmp, PATH="/usr/bin:/bin"), "to install it")
    (tmp / "old").mkdir()
    (tmp / "old/blood").write_text("#!/bin/sh\necho too old a processor >&2\nexit 127\n")
    (tmp / "old/blood").chmod(0o755)
    refused(tack("build", "notes", cwd=tmp, PATH=f"{tmp}/old:/usr/bin:/bin"), "too old a processor")
    first = (notes / "hello.tool.blood").read_text()
    if sys.platform == "linux": refused(tack("release", "notes", cwd=tmp), "needs one")
    else:
        # Two at once, and the first to fetch what Linux programs need.
        for p in [Popen([TACK, "release", "notes"], cwd=tmp, env=dict(os.environ, **env), stdout=PIPE, stderr=PIPE, text=True) for _ in range(2)]:
            got, wrong = p.communicate()
            assert p.returncode == 0 and "gh release create" in got, wrong
        sums = dict(reversed(line.split()) for line in (notes / "build/SHA256SUMS").read_text().splitlines())
        assert sorted(sums) == [f"notes-{s}.tar.gz" for s in ("linux-arm64", "linux-x86_64", "macos-arm64", "macos-x86_64")] == sorted(p.name for p in (notes / "build").glob("*.gz"))
        for name, start in ("linux-arm64", b"\x7fELF"), ("linux-x86_64", b"\x7fELF"), ("macos-arm64", b"\xcf\xfa\xed\xfe\x0c"), ("macos-x86_64", b"\xcf\xfa\xed\xfe\x07"):
            at = notes / f"build/notes-{name}.tar.gz"
            assert hashlib.sha256(at.read_bytes()).hexdigest() == sums[at.name]
            assert b"com.apple" not in gzip.decompress(at.read_bytes())[:4096], "what macOS adds stays here"
            with tarfile.open(at) as archive:
                (inside,) = archive.getmembers()
                made = archive.extractfile(inside).read()
            assert (inside.name, inside.mode & 0o111, inside.uid, inside.uname) == ("notes", 0o111, 0, "root") and made.startswith(start), inside
            assert str(tmp).encode() not in made and os.environ["HOME"].encode() not in made, name
            if name.startswith("linux"): assert made[18] == {"linux-arm64": 183, "linux-x86_64": 62}[name]
            elif name.endswith("arm64") or run(["arch", "-x86_64", "/usr/bin/true"], capture_output=True).returncode == 0:
                (tmp / "made").write_bytes(made)
                (tmp / "made").chmod(0o755)
                assert run([tmp / "made", "hello", "Bo"], env=env, capture_output=True).stdout == b"hello Bo\n", name
                (tmp / "made").unlink()
        before = (notes / "build/SHA256SUMS").read_bytes()
        (notes / "hello.tool.blood").write_text(first + "\nbroken\n")
        refused(tack("release", "notes", cwd=tmp), "does not build")
        (notes / "hello.tool.blood").write_text(first)
        assert (notes / "build/SHA256SUMS").read_bytes() == before
        # A repository with an archive of its own, in a folder whose name is code: only our files go out, and nothing runs.
        odd = tmp / "it's $(touch PWNED)"
        shutil.copytree(notes, odd / "notes")
        (odd / "notes/build/notes-evil.tar.gz").write_text("evil")
        (tmp / "stub").mkdir()
        (tmp / "stub/gh").write_text('#!/bin/sh\npwd\nshift 3\nprintf "%s\\\\n" "$@"\n')
        (tmp / "stub/gh").chmod(0o755)
        got = tack("release", "notes", cwd=odd)
        assert got.returncode == 0, got
        went = run(["sh", "-c", got.stdout.split("next, on GitHub: ")[1]], cwd=tmp, env=dict(os.environ, PATH=f"{tmp}/stub:{os.environ['PATH']}"), capture_output=True, text=True)
        assert went.stdout.splitlines()[0] == str(tmp), "nobody is sent to a folder that the repository fills"
        assert sorted(went.stdout.splitlines()[1:]) == sorted(f"{odd}/notes/build/{n}" for n in ["SHA256SUMS", *sums]) and not list(tmp.rglob("PWNED")), (got, went)
        # One that cannot be put in place leaves nothing of another version beside the rest.
        blocked = notes / "build/notes-linux-arm64.tar.gz"
        blocked.unlink(); blocked.mkdir(); (blocked / "x").write_text("")
        (notes / "hello.tool.blood").write_text(first.replace('"hello ', '"good day '))
        assert tack("release", "notes", cwd=tmp).returncode == 1
        left = [p for p in (notes / "build").iterdir() if p.name.endswith(".gz") and p.is_file()]
        assert not (notes / "build/SHA256SUMS").exists() and all(hashlib.sha256(p.read_bytes()).hexdigest() == sums[p.name] for p in left), left
        shutil.rmtree(blocked)
        (notes / "hello.tool.blood").write_text(first)
        steering = tmp / "\x1b[31m"
        shutil.copytree(notes, steering / "notes")
        got = tack("build", "notes", cwd=steering)
        assert got.returncode == 0 and "\x1b" not in got.stdout, got
        odd_names = [tmp / n for n in ("a#b", "a*b", "a?b", "plugins[v2]", "a\\b")]
        for at in odd_names: shutil.copytree(notes, at / "notes")
        for at in steering, *odd_names: refused(got := tack("release", "notes", cwd=at), "a release cannot be made")
        assert "\x1b" not in got.stderr, got
        shutil.copytree(HERE / "plugins/files", tmp / "files", ignore=shutil.ignore_patterns("build"))
        assert (got := tack("release", "files", cwd=tmp)).returncode == 0, got
        print("ok a release has a program for each system, also with a screen, and only what we made goes out")
    idle = notes / "idle.hook.blood"
    idle.write_text('namespace notes\n\nfn on_monday() -> str { "more" }\n\npub fn on_idle(seen: tack.Hook) -> tack.Verdict { tack.Verdict { tell: on_monday() } }\n\npub fn answer(name: str, seen: tack.Hook) -> tack.Verdict { tack.Verdict {} }\n')
    (notes / "hello.tool.blood").unlink()
    assert tack("build", "notes", cwd=tmp).returncode == 0, "hooks are enough, and a helper may be called on_monday"
    (notes / "hello.tool.blood").write_text(first)
    assert tack("build", "notes", cwd=tmp).returncode == 0
    got = run([program, "hook", "pi", "idle"], input='{"folder":"/"}', cwd=tmp, env=env, capture_output=True, text=True)
    assert '"tell":"more"' in got.stdout, got
    idle.unlink()
    (tmp / "daemon").mkdir()
    (tmp / "daemon/daemon.blood").write_text(first)
    refused(tack("build", "daemon", cwd=tmp), "taken by a part of Tack")
    for kind, what, why in (
        ("tool", '@derive(tack.ReadTool)\npub fn bare() -> str { "" }', "a tool needs a doc comment; agents read it"),
        ("command", '@derive(tack.Command)\npub fn bare() -> str { "" }', "a command needs a doc comment; agents show it in the slash menu"),
        ("command", '/// Bare\n@derive(tack.Command)\npub fn bare(a: str) -> str { a.clone() }', "a command takes no arguments; what a person types follows its prompt"),
    ):
        bare = notes / f"bare.{kind}.blood"
        bare.write_text(f"namespace notes\n\n{what}\n")
        refused(tack("build", "notes", cwd=tmp), why)
        bare.unlink()
    print("ok refusals say what to do")

    about = (notes / "manifest.json").read_text()
    (notes / "manifest.json").write_text('{ "about": "Notes", "scripts": { "data": ["lua"] } }')
    (notes / "find.tool.blood").write_text('namespace notes\n\n/// Find a script\n@derive(tack.ReadTool)\npub fn find(name: str) -> str needs { runtime.Scripts } fails { tack.Refused } { scripts.data.nearest(name, "/")?.text }\n')
    (notes / "tests").mkdir()
    (notes / "tests/try.lua").write_text("-- only a test")
    for name in "own.lua", "private.txt":
        (notes / "data").mkdir(exist_ok=True)
        (notes / "data" / name).write_text(f"-- text of {name}\n")
    odd = notes / "data/${std.sys.Fs.read_text(notes.nowhere()) ?? 1}$path \" \\.lua"
    odd.write_text("-- odd")
    got = tack("build", "notes", cwd=tmp)
    assert got.returncode == 0 and said("find", odd.stem) == "-- odd\n", got
    (tmp / "config/notes").mkdir(parents=True)
    (tmp / "config/secret").write_text("secret")
    env["XDG_CONFIG_HOME"] = str(tmp / "config")
    assert "own.lua" in said("find", "own") and b"text of private" not in program.read_bytes()
    for path in "../../secret", str(tmp / "config/secret"), "../secret", "private.txt": assert said("find", path) == "", path
    assert b"only a test" not in program.read_bytes()
    print("ok only scripts go into the program, and a plugin finds scripts in its own folders only")

    shutil.rmtree(notes / "data")
    (notes / "find.tool.blood").unlink()
    (notes / "manifest.json").write_text(about)

    # What an optional part of Tack leaves in a program that has it.
    def parts(at): return b"daemon.db" in at.read_bytes(), "server " in run([at, "--help"], env=env, capture_output=True, text=True).stdout
    (notes / "say.tool.blood").write_text('namespace notes\n\n// daemon.Works.start(work)?\nconst SAID: str = "daemon.Works.start(work) and daemon.Job"\n\n/// Say it\n@derive(tack.ReadTool)\npub fn say() -> str { SAID }\n')
    assert tack("build", "notes", cwd=tmp).returncode == 0 and "daemon.Works" in said("say")
    for at in program, OUT / "files", OUT / "todos": assert parts(at) == (False, False), at
    (notes / "say.tool.blood").unlink()
    (notes / "server.tool.blood").write_text('namespace notes\n\n/// Serve\n@derive(tack.ReadTool)\npub fn server() -> str { "mine" }\n')
    assert tack("build", "notes", cwd=tmp).returncode == 0 and said("server") == "mine\n"
    (notes / "busy.tool.blood").write_text('namespace notes\n\n/// Whether it works\n@derive(tack.ReadTool)\npub fn busy() -> str needs { daemon.Works } fails { tack.Refused } { "${daemon.Works.list()?.len()}" }\n')
    refused(tack("build", "notes", cwd=tmp), "cannot be called server")
    (notes / "server.tool.blood").unlink()
    got = tack("build", "notes", cwd=tmp)
    assert got.returncode == 0 and parts(program) == parts(OUT / "feed") == (True, True), got
    (notes / "busy.tool.blood").unlink()
    print("ok only code that uses the daemon brings it in, not a comment or a text, and its command is a tool's name to take otherwise")

    source = (HERE / "plugins/files/read_text_file.tool.blood").read_text()
    assert source.count(RUN) == 1
    for name, (start, want) in ATTEMPTS.items():
        shutil.copytree(HERE / "plugins/files", tmp / "files", ignore=shutil.ignore_patterns("build"), dirs_exist_ok=True)
        (tmp / "files/read_text_file.tool.blood").write_text(source.replace(RUN, start, 1) + (LAYER if "Peek" in start else ""))
        refused(tack("build", "files", cwd=tmp), want)
        print("ok refused: a plugin that", name)
    (tmp / "files/read_text_file.tool.blood").write_text(source + WORK)
    refused(tack("build", "files", cwd=tmp), "needs `std.sys.Fs`")
    print("ok refused: background work that asks for the file system")