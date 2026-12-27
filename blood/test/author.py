"""`tack new` and `tack build`, and plugins that reach past their workspace, which must not build.

    python3 test/author.py <folder from build.sh>, with blood on PATH
"""
import os, shutil, sys, tempfile
from pathlib import Path
from subprocess import PIPE, Popen, run

HERE = Path(__file__).resolve().parent.parent
TACK = str(Path(sys.argv[1]).resolve() / "tack")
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
WORK = "\npub fn work() needs { tack.Job, std.sys.Fs } fails { tack.Refused } {\n    tack.Job.sleep(1.0)?\n" + PEEK + "}\n"


def tack(*args, cwd, **env): return run([TACK, *args], cwd=cwd, env=dict(os.environ, TACK_HOME=str(tmp / "home"), **env), capture_output=True, text=True)


def refused(got, why): assert got.returncode == 1 and why in got.stderr and not got.stdout, got


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp).resolve()
    env = {"HOME": str(tmp), "TACK_HOME": str(tmp / "home")}
    assert tack("new", "notes", cwd=tmp).returncode == 0
    notes, program = tmp / "notes", tmp / "notes/build/notes"
    assert os.listdir(notes) == ["notes.blood"]

    def said(*args): return run([program, *args], cwd=tmp, env=env, capture_output=True, text=True).stdout
    got = tack("build", cwd=notes)
    assert got.returncode == 0 and "hello (reads)" in got.stdout and said("hello", "--name", "Bo") == "hello Bo\n", got
    print("ok a new plugin builds in an empty folder")

    (notes / "more.blood").write_text("namespace notes\n\n/// Keep a note\n@derive(tack.WriteTool)\npub fn keep(text: str) -> str " + RUN.replace("{\n", "{\n    tack.Workspace.write(\"note\", text)?\n    \"kept\"\n}\n"))
    got = tack("build", "notes", cwd=tmp)
    assert "keep (writes)" in got.stdout and said("keep", "--text", "x") == "kept\n" and (tmp / "note").read_text() == "x", got
    (notes / "more.blood").unlink()
    assert "keep" not in tack("build", "notes", cwd=tmp).stdout and "keep" not in said("--help")
    run(["git", "init", "-q"], cwd=notes, check=True)
    assert run(["git", "status", "--short"], cwd=notes, capture_output=True, text=True).stdout == "?? notes.blood\n"
    print("ok a file added, then removed; git sees only the author's")

    (notes / "odd.blood").write_text('namespace notes\n\nconst EXAMPLE: str = """\n@derive(tack.ReadTool)\npub fn help()\n"""\n\n/// One\n    @derive(tack.ReadTool)\n    pub fn one() -> str { "1" }\n\n/// Two\n@derive(tack.WriteTool) pub fn two() -> str { "2" }\n')
    shutil.rmtree(notes / "build")
    both = [Popen([TACK, "build", "notes"], cwd=tmp, env=dict(os.environ, **env), stdout=PIPE, stderr=PIPE, text=True) for _ in range(3)]
    for p in both:
        got, wrong = p.communicate()
        assert p.returncode == 0 and all(t in got for t in ("hello (reads)", "one (reads)", "two (writes)")), wrong
    (notes / "odd.blood").unlink()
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
    (theirs / "theirs.blood").write_text((notes / "notes.blood").read_text().replace("namespace notes", "namespace theirs"))
    links = ".work", ".work/theirs", ".work/theirsmain", ".work/library/tack", "theirs", "theirs.new"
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
    for bad in "tackle", "std", "jsonrpc": refused(tack("new", bad, cwd=tmp), "taken")
    (tmp / "empty").mkdir()
    refused(tack("build", "empty", cwd=tmp), "no function marked")
    refused(tack("build", "notes", cwd=tmp, PATH="/usr/bin:/bin"), "install the Blood")
    first = (notes / "notes.blood").read_text()
    (notes / "notes.blood").write_text(first + '\npub fn on_idel(seen: tack.Hook) -> tack.Verdict { tack.Verdict {} }\n')
    refused(tack("build", "notes", cwd=tmp), "there is no hook on_idel")
    (notes / "notes.blood").write_text('namespace notes\n\nfn on_monday() -> str { "more" }\n\npub fn on_idle(seen: tack.Hook) -> tack.Verdict { tack.Verdict { tell: on_monday() } }\n')
    assert tack("build", "notes", cwd=tmp).returncode == 0, "hooks are enough, and a helper may be called on_monday"
    (notes / "notes.blood").write_text(first + '\npub fn on_idle(seen: tack.Hook) -> tack.Verdict { tack.Verdict { tell: "more" } }\n')
    assert tack("build", "notes", cwd=tmp).returncode == 0
    idle = run([program, "hook", "pi", "idle"], input='{"folder":"/"}', cwd=tmp, env=env, capture_output=True, text=True)
    assert '"tell":"more"' in idle.stdout, idle
    (notes / "notes.blood").write_text("namespace notes\n\n@derive(tack.ReadTool)\npub fn bare() -> str { \"\" }\n")
    refused(tack("build", "notes", cwd=tmp), "needs a doc comment")
    print("ok refusals say what to do")

    (notes / "notes.blood").write_text('namespace notes\n\n/// Find a script\n@derive(tack.ReadTool)\npub fn find(path: str) -> str needs { tack.Scripts } fails { tack.Refused } { tack.Scripts.nearest(path, "/")?.text }\n')
    for name in "own.lua", "private.txt":
        (notes / "data").mkdir(exist_ok=True)
        (notes / "data" / name).write_text(f"-- text of {name}\n")
    odd = notes / "data/${std.sys.Fs.read_text(notes.nowhere()) ?? 1}$path \" \\.lua"
    odd.write_text("-- odd")
    got = tack("build", "notes", cwd=tmp)
    assert got.returncode == 0 and said("find", f"data/{odd.name}") == "-- odd\n", got
    (tmp / "config/notes").mkdir(parents=True)
    (tmp / "config/secret").write_text("secret")
    env["XDG_CONFIG_HOME"] = str(tmp / "config")
    assert "own.lua" in said("find", "data/own.lua") and b"text of private" not in program.read_bytes()
    for path in "../secret", str(tmp / "config/secret"), "data/../../secret", "data/private.txt": assert said("find", path) == "", path
    print("ok only Lua files go into the program, and a plugin finds scripts in its own folders only")

    source = (HERE / "files/files.blood").read_text()
    assert source.count(RUN) == 2
    for name, (start, want) in ATTEMPTS.items():
        shutil.copytree(HERE / "files", tmp / "files", ignore=shutil.ignore_patterns("build"), dirs_exist_ok=True)
        (tmp / "files/files.blood").write_text(source.replace(RUN, start, 1) + (LAYER if "Peek" in start else ""))
        refused(tack("build", "files", cwd=tmp), want)
        print("ok refused: a plugin that", name)
    (tmp / "files/files.blood").write_text(source + WORK)
    refused(tack("build", "files", cwd=tmp), "needs `std.sys.Fs`")
    print("ok refused: background work that asks for the file system")
