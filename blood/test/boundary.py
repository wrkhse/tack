"""A plugin that reaches past its workspace must not compile: `python3 test/boundary.py`, with blood on PATH."""
import shutil, tempfile
from pathlib import Path
from subprocess import run

HERE = Path(__file__).resolve().parent.parent
RUN = "needs { tack.Workspace } fails { tack.Refused } {\n"
PEEK = "    let _ = std.sys.Fs.exists(\"/etc/passwd\") ?? false\n"
ATTEMPTS = {
    # name: (what replaces the first line of the plugin's run, what the compiler must say)
    "unchanged": (RUN, None),
    "asks for the file system": (RUN.replace("Workspace }", "Workspace, std.sys.Fs }") + PEEK, "needs `std.sys.Fs`"),
    "uses it without asking": (RUN + PEEK, "needs `std.sys.Fs`"),
    "provides it to itself": (RUN + "    provide { std.sys.SystemFs } {\n    " + PEEK + "    }\n", "refused"),
}
for name, (start, want) in ATTEMPTS.items():
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp) / "w"
        shutil.copytree(HERE, copy, ignore=shutil.ignore_patterns("vendor", ".blood"))
        plugin = copy / "files/files.blood"
        source = plugin.read_text()
        assert source.count(RUN) == 2
        plugin.write_text(source.replace(RUN, start, 1))
        got = run(["blood", "check"], cwd=copy, capture_output=True, text=True)
        said = got.stdout + got.stderr
        assert (got.returncode == 0) == (want is None) and (want or "") in said, f"{name}: {said}"
        print("ok", name, "" if want is None else "| " + next(l for l in said.splitlines() if "rejected" in l or "error" in l)[:170])
