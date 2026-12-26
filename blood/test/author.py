"""`tack new` and `tack build`, and plugins that reach past their workspace, which must not build.

    python3 test/author.py <folder from build.sh>, with blood on PATH
"""
import os, shutil, sys, tempfile
from pathlib import Path
from subprocess import run

HERE = Path(__file__).resolve().parent.parent
TACK = str(Path(sys.argv[1]).resolve() / "tack")
RUN = "needs { tack.Workspace } fails { tack.Refused } {\n"
PEEK = "    let _ = std.sys.Fs.exists(\"/etc/passwd\") ?? false\n"
ATTEMPTS = {
    # name: (what replaces the first line of the plugin's first tool, what the compiler must say)
    "asks for the file system": (RUN.replace("Workspace }", "Workspace, std.sys.Fs }") + PEEK, "needs `std.sys.Fs`"),
    "uses it without asking": (RUN + PEEK, "needs `std.sys.Fs`"),
    "provides it to itself": (RUN + "    provide { std.sys.SystemFs } {\n    " + PEEK + "    }\n", "does not declare capability"),
}


def tack(*args, cwd, **env): return run([TACK, *args], cwd=cwd, env=dict(os.environ, **env), capture_output=True, text=True)


def refused(got, why): assert got.returncode == 1 and why in got.stderr and not got.stdout, got


with tempfile.TemporaryDirectory() as tmp:
    tmp = Path(tmp).resolve()
    env = {"TACK_HOME": str(tmp / "home")}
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

    refused(tack("new", "notes", cwd=tmp), "already there")
    for bad in "my-notes", "2do", "Notes", "tackle": refused(tack("new", bad, cwd=tmp), "small letters")
    refused(tack("build", "home", cwd=tmp), "no function marked")
    refused(tack("build", "notes", cwd=tmp, PATH="/usr/bin:/bin"), "not installed")
    (notes / "notes.blood").write_text("namespace notes\n\n@derive(tack.ReadTool)\npub fn bare() -> str { \"\" }\n")
    refused(tack("build", "notes", cwd=tmp), "needs a doc comment")
    print("ok refusals say what to do")

    source = (HERE / "files/files.blood").read_text()
    assert source.count(RUN) == 2
    for name, (start, want) in ATTEMPTS.items():
        shutil.copytree(HERE / "files", tmp / "files", ignore=shutil.ignore_patterns("build"), dirs_exist_ok=True)
        (tmp / "files/files.blood").write_text(source.replace(RUN, start, 1))
        refused(tack("build", "files", cwd=tmp), want)
        print("ok refused: a plugin that", name)
