"""Saved grants, end to end: `python3 files/grants.py <files binary>`. Mirrors fixtures/filesystem/tests/grants.rs."""
import json, os, subprocess, sys, tempfile
from pathlib import Path

BIN = str(Path(sys.argv[1]).resolve())
INIT = [{"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"}]


class Home:
    def __init__(self, tmp, name):
        self.path = Path(tmp).resolve() / name
        self.path.mkdir()
        self.folder = self.path / ".config/filesystem"
        self.toml = self.folder / "grants.toml"

    def dir(self, name):
        (self.path / name).mkdir(exist_ok=True)
        return str(self.path / name)

    def run(self, *args, stdin="", **env):
        return subprocess.run([BIN, *args], input=stdin, env={"HOME": str(self.path), **env}, cwd=self.path,
                              capture_output=True, text=True, timeout=30)

    def grant(self, *args):
        out = self.run("grant", *args)
        assert out.returncode == 0, out
        return out.stdout.strip()

    def refuses(self, named, *args):
        out = self.run(*args)
        assert out.returncode != 0 and out.stderr.startswith(f"Error: {named}"), (named, args, out)

    def mcp(self, method, params=None):
        lines = [*INIT, {"jsonrpc": "2.0", "id": 2, "method": method, "params": params or {}}]
        out = self.run("--mcp", stdin="".join(json.dumps(line) + "\n" for line in lines))
        return json.loads(out.stdout.splitlines()[1])

    def tools(self):
        return [t["name"] for t in self.mcp("tools/list")["result"]["tools"]]

    def write(self, path):
        return self.mcp("tools/call", {"name": "write_file", "arguments": {"path": str(path), "content": "hi"}})


def saved_and_listed(h):
    assert h.grant("--json") == "[]" and not h.folder.exists(), "listing must not write"
    work, ref = h.dir("work"), h.dir("reference")
    os.umask(0)
    h.grant("--write", work, "--read", ref)
    os.umask(0o022)
    assert h.toml.read_text() == f'read = ["{ref}"]\nwrite = ["{work}"]\n'
    assert h.toml.stat().st_mode & 0o777 == 0o600 and h.folder.stat().st_mode & 0o777 == 0o700
    assert json.loads(h.grant("--json")) == [{"need": "FsRead", "path": ref}, {"need": "FsWrite", "path": work}]
    h.grant("--write", work)
    assert h.toml.read_text().count(work) == 1, "granting twice saves once"


def follows_xdg(h):
    assert h.run("grant", "--write", h.dir("work"), XDG_CONFIG_HOME=str(h.path / "xdg")).returncode == 0
    assert (h.path / "xdg/filesystem/grants.toml").is_file() and not h.folder.exists()
    assert h.run("grant", "--write", h.dir("work"), XDG_CONFIG_HOME="xdg").returncode == 0
    assert h.toml.is_file(), "a relative XDG_CONFIG_HOME is ignored"
    assert "grant_no_home" in h.run("--help", HOME="rel").stderr


def read_only(h):
    ref = h.dir("reference")
    h.grant("--read", ref)
    assert h.tools() == ["read_text_file"]
    target = Path(ref) / "notes"
    h.refuses("not_granted write-file", "write-file", str(target), "hi")
    assert "grant --help" in h.run("--help").stdout
    assert "error" in h.write(target) and not target.exists()


def write_works(h):
    target = Path(h.dir("work")) / "notes"
    h.grant("--write", "~/work")
    assert h.tools() == ["read_text_file", "write_file"], "and grant is not served"
    assert not h.write(target)["result"].get("isError") and target.read_text() == "hi"
    assert h.write(h.path / "outside")["result"]["isError"] and not (h.path / "outside").exists()


def removed(h):
    work, gone = h.dir("work"), h.dir("gone")
    h.grant("--write", work, "--write", gone, "--exec", "/bin/ls")
    os.rmdir(gone)
    h.grant("--remove", "--write", gone, "--exec", "/bin/ls")
    assert h.toml.read_text() == f'read = []\nwrite = ["{work}"]\n'
    h.grant("--remove", "--write", work)
    assert h.tools() == []


def unsafe_paths(h):
    work = h.dir("work")
    (h.path / "file").write_text("")
    for path, named in {"work": "grant_relative work", f"{work}/../work": "grant_parent",
                        f"{h.path}/missing": "grant_missing", f"{h.path}/file": "grant_not_folder"}.items():
        h.refuses(named, "grant", "--write", path)
    h.refuses("grant_not_file", "grant", "--exec", work)
    assert not h.toml.exists()


def symlink_is_its_target(h):
    work = h.dir("work")
    (h.path / "link").symlink_to(work)
    h.grant("--write", str(h.path / "link"))
    assert h.toml.read_text() == f'read = []\nwrite = ["{work}"]\n'


def hostile_file(h):
    def refused(named):
        for args in ["--help"], ["grant"], ["--mcp"], ["grant", "--read", h.dir("other")]:
            h.refuses(named, *args)

    h.grant("--write", h.dir("work"))
    good = h.toml.read_text()
    h.toml.chmod(0o622)
    refused("grant_owner")
    h.toml.chmod(0o600)
    h.folder.chmod(0o777)
    refused("grant_owner")
    h.folder.chmod(0o700)
    if os.geteuid() != 0:
        h.toml.chmod(0)
        refused("grant_io")
        h.toml.chmod(0o600)
    for text, named in {"host = []": "grant_parse", 'read = "/a"': "grant_parse", "read = [": "grant_parse",
                        'read = ["/a"]\nread = ["/b"]': "grant_parse", 'write = ["relative"]': "grant_relative relative",
                        'write = ["/a/../b"]': "grant_parent /a/../b", 'write = ["/a/./b"]': "grant_parent",
                        f"read = {json.dumps([f'/f{i}' for i in range(65)])}": "grant_limit",
                        f'read = ["/{"p" * 4096}"]': "grant_limit", " " * 1048577: "grant_limit"}.items():
        h.toml.write_text(text)
        refused(named)
    for text in f"read = {json.dumps([f'/f{i}' for i in range(64)])}", " " * 1048576:
        h.toml.write_text(text)
        h.grant()
    h.toml.unlink()
    h.toml.mkdir()
    refused("grant_symlink")
    h.toml.rmdir()
    os.mkfifo(h.toml, 0o600)
    refused("grant_symlink")
    h.toml.unlink()
    (h.path / "elsewhere").write_text(good)
    h.toml.symlink_to(h.path / "elsewhere")
    refused("grant_symlink")


def config_is_a_file(h):
    (h.path / ".config").write_text("")
    h.refuses("grant_io", "grant")


def interrupted_save(h):
    h.grant("--read", h.dir("work"))
    (h.folder / ".grants.toml.new").write_text("stale")
    h.grant("--write", h.dir("work"))
    assert not (h.folder / ".grants.toml.new").exists() and "stale" not in h.toml.read_text()


def quoted_path(h):
    odd = h.dir('a "b" \\ λ')
    h.grant("--write", odd)
    assert json.loads(h.grant("--json")) == [{"need": "FsWrite", "path": odd}]
    assert not h.write(Path(odd) / "f")["result"].get("isError")


with tempfile.TemporaryDirectory() as tmp:
    for check in [saved_and_listed, follows_xdg, read_only, write_works, removed, unsafe_paths, symlink_is_its_target,
                  hostile_file, config_is_a_file, interrupted_save, quoted_path]:
        check(Home(tmp, check.__name__))
        print("ok", check.__name__)
