"""Folders on other machines: `--on` for a tool, an install and a removal, and the names that `--as` keeps.

    python3 lib/tests/places.py <folder from build.sh>
"""
import json, os, shutil, tempfile
from pathlib import Path
from subprocess import run

from checks import FILES, TODOS, Client, Home

SSH = Path(__file__).resolve().parent / "fixtures/bin"


def machine(tmp, name):
    """Another machine for the ssh in `tmp`/bin: a folder on it, where the plugins are installed too."""
    home = Path(tmp) / "machines" / name
    (home / ".tack/bin").mkdir(parents=True)
    (home / "my site").mkdir()
    shutil.copytree(SSH, Path(tmp) / "bin", dirs_exist_ok=True)
    for program in FILES, TODOS: shutil.copy(program, home / ".tack/bin")
    return home / "my site"


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        tmp = str(Path(tmp).resolve())
        d, here = Home(tmp), Path(tmp) / "here"
        here.mkdir()
        site = machine(tmp, "me@studio.example.com")
        d.env.update(HOME=tmp, PATH=f"{tmp}/bin:{os.environ['PATH']}")
        at = f"me@studio.example.com:{site}"

        def ask(program, *args):
            got = run([program, *args], env=d.env, cwd=here, capture_output=True, text=True, timeout=30)
            return got.returncode, got.stdout.strip(), got.stderr

        def refused(program, *args):
            code, out, said = ask(program, *args)
            assert code == 1 and not out and said.startswith("Error: "), (args, code, out, said)
            return said

        (site / "a.txt").write_text("there")
        (here / "a.txt").write_text("here")
        got = ask(FILES, "--on", at, "read-text-file", "a.txt")
        assert got == (0, "there", ""), got
        assert ask(FILES, "read-text-file", "a.txt", f"--on={at}") == (0, "there", "")
        assert not (d.home / "places.json").exists()
        code, out, said = ask(FILES, "--on", at, "--as", "studio", "read-text-file", "a.txt")
        assert (code, out) == (0, "there") and "studio is now" in said, said
        assert ask(TODOS, "--on", "studio", "add-todo", "paint")[0] == 0, "every plugin knows the name"
        assert "paint" in (site / "TODO.md").read_text() and not (here / "TODO.md").exists()
        assert ask(FILES, "read-text-file", "a.txt") == (0, "here", "")
        print("ok one command, there or here, by address or by name")

        assert "there is no machine called nowhere; there is studio" in refused(FILES, "--on", "nowhere", "read-text-file", "a.txt")
        assert "studio is already" in refused(FILES, "--on", "me@else.example.com:/x", "--as", "studio", "read-text-file", "a.txt")
        assert "short name too, such as --as studio" in refused(FILES, "install", "opencode", "--on", at)
        assert "leave out --on" in refused(FILES, "upgrade", "--on", "studio")
        for wrong in "Stu", "a-b", "a b": assert "small letters" in refused(FILES, "--on", at, "--as", wrong, "read-text-file", "a.txt")
        for wrong in ":/x", "host:": assert "HOST:FOLDER" in refused(FILES, f"--on={wrong}", "read-text-file", "a.txt")
        assert "needs a place" in refused(FILES, "--on=-oProxyCommand=true:/x", "read-text-file", "a.txt")
        shutil.move(f"{tmp}/machines", f"{tmp}/off")
        assert "studio does not answer" in refused(FILES, "--on", "studio", "read-text-file", "a.txt")
        shutil.move(f"{tmp}/off", f"{tmp}/machines")
        assert "fs_denied" in refused(FILES, "--on", "studio", "read-text-file", "../.tack/bin/files")
        print("ok each mistake is said in words")

        plugins = Path(tmp) / ".config/opencode/plugins"
        for more in [], ["--on", "studio"]: assert ask(FILES, "install", "opencode", *more)[0] == 0
        assert sorted(p.name for p in plugins.iterdir()) == ["files", "files_studio"]
        before = (plugins / "files_studio/index.js").read_text()
        assert ask(FILES, "upgrade")[0] == 0 and (plugins / "files_studio/index.js").read_text() == before
        assert ask(FILES, "install", "opencode", "--remove")[0] == 0
        assert sorted(p.name for p in plugins.iterdir()) == ["files_studio"]
        code, out, _ = ask(FILES, "install", "opencode", "--remove", "--on", "studio")
        assert code == 0 and "no agent has files now" in out and not list(plugins.iterdir()), out
        print("ok one install for each folder, and each goes alone")

        (d.home / "places.json").write_text("{")
        assert "cannot be read" in refused(FILES, "--on", "studio", "read-text-file", "a.txt")
        assert ask(FILES, "read-text-file", "a.txt") == (0, "here", ""), "what is here needs no names"
        print("ok a broken list of names stops only what needs it")
