"""An event reaches an open Codex and Pi that is waiting for its person, and one that was closed when it is opened again.

    python3 lib/tests/windows.py <folder from build.sh> [codex|pi ...]

Both run in a terminal of their own with a scripted model, and every home is a scratch folder. Needs node, codex and pi on PATH.
"""
import fcntl, json, os, pty, re, struct, sys, tempfile, termios, time
from select import select
from subprocess import PIPE, Popen

agents = sys.argv[2:] or ["codex", "pi"]
sys.argv = [*sys.argv[:2], "none"]
from deliver import MODEL, Home, first_line

WATCH = {"own": "watch", "input": {"name": "builds"}}


class Window:
    def __init__(self, h, env, command):
        self.said = b""
        self.pid, self.fd = pty.fork()
        if not self.pid:
            os.chdir(h.dir / "work")
            os.execvpe(command[0], command, dict(env, TERM="xterm-256color"))
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))

    def until(self, done, seconds, what):
        """Reads what it draws meanwhile, or it would stop."""
        end = time.time() + seconds
        while not done():
            assert time.time() < end, (what, self.text()[-1500:])
            if select([self.fd], [], [], 0.2)[0]: self.said += os.read(self.fd, 65536)

    def text(self): return re.sub(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(\x07|\x1b\\\\)|[\x00-\x08\x0b-\x1f]", "", self.said.decode("utf8", "replace"))

    def wait(self, seconds):
        end = time.time() + seconds
        self.until(lambda: time.time() > end, seconds + 1, "")

    def type(self, text):
        os.write(self.fd, text.encode()); self.wait(0.5); os.write(self.fd, b"\r")

    def __enter__(self): return self
    def __exit__(self, *_):
        os.kill(self.pid, 9)
        os.close(self.fd)
        os.waitpid(self.pid, 0)


def codex(h, port):
    base = {"name": "fake", "base_url": f"http://127.0.0.1:{port}/v1", "env_key": "FAKE_KEY", "wire_api": "responses", "supports_websockets": False}
    config = h.dir / "codex/config.toml"
    config.write_text("check_for_update_on_startup = false\n" + config.read_text())
    with config.open("a") as f:
        f.write("\n".join(["", '[plugins."sourcefed@tack-sourcefed".mcp_servers.sourcefed]', 'default_tools_approval_mode = "approve"', f'[projects."{h.dir}/work"]', 'trust_level = "trusted"', "[tui]", "screen_reader_detection_done = true",
                           "[model_providers.fake]", *(f"{k} = {json.dumps(v)}" for k, v in base.items()), ""]))
    command = ["--no-alt-screen", "-s", "workspace-write", "-m", "gpt-5.5", "-c", 'model_provider="fake"']
    return ["codex", *command], lambda ident: ["codex", "resume", ident, *command]


def pi(h, port):
    (h.dir / "pi/models.json").write_text(json.dumps({"providers": {"fake": {"baseUrl": f"http://127.0.0.1:{port}/v1", "api": "openai-completions", "apiKey": "dummy", "models": [{"id": "scripted"}]}}}))
    (h.dir / "pi/settings.json").write_text(json.dumps({"defaultProvider": "fake", "defaultModel": "scripted", "defaultThinkingLevel": "off", "compaction": {"enabled": False}, "retry": {"enabled": False}}))
    return ["pi", "--offline"], lambda ident: ["pi", "--offline", "--session", ident]


for agent in agents:
    with tempfile.TemporaryDirectory(dir="/tmp", ignore_cleanup_errors=True) as tmp, Home(tmp) as h:
        for f in "codex", "pi": (h.dir / f).mkdir()
        h.env |= {"CODEX_HOME": str(h.dir / "codex"), "PI_CODING_AGENT_DIR": str(h.dir / "pi")}
        h("install", agent)
        (h.dir / "script.json").write_text(json.dumps([{"search": "sourcefed watch"}, WATCH] if agent == "codex" else [{"name": "sourcefed_watch", "input": WATCH["input"]}, {"name": "bash", "input": {"command": "sleep 5"}}]))
        log = h.dir / "requests.jsonl"
        model = Popen(["node", MODEL, h.dir / "script.json", log], stdout=PIPE)
        first, again = globals()[agent](h, first_line(model, r"(\d+)\n"))
        env = dict(h.env, FAKE_KEY="dummy")
        def heard(text): return lambda: log.exists() and text in log.read_text().splitlines()[-1]
        try:
            with Window(h, env, first) as w:
                w.wait(5)
                if "Meet GPT" in w.text(): os.write(w.fd, b"\x1b[B"); w.type("")
                w.wait(2)
                w.type("go")
                w.until(lambda: "builds" in h("watching"), 30, "it does not watch")
                if agent == "pi": h("send", "builds", "0:While you were busy")
                if agent == "pi": w.until(heard("While you were busy"), 60, "it did not come to a busy agent")
                w.wait(8)
                assert agent != "pi" or log.read_text().splitlines()[-1].count("While you were busy") == 1, "it came never or twice to a busy agent"
                began = time.time()
                h("send", "builds", "1:The deploy broke")
                w.until(heard("builds: The deploy broke"), 60, "an idle agent did not wake")
                took = time.time() - began
                w.until(lambda: h("events").endswith("[sent]"), 20, "it does not count as sent")
                w.wait(3)
                assert log.read_text().splitlines()[-1].count("The deploy broke") == 1, "it came twice"
                assert agent != "codex" or "[sourcefed: the person did not write this]" in log.read_text().splitlines()[-1]
                session = next(l for l in map(json.loads, h("logs", "--json").splitlines()) if l["call"] == "event builds 1")["session"]
                before = len(log.read_text().splitlines())
                if agent == "pi":
                    source = h.dir / "config/sourcefed/sources"; source.mkdir(parents=True)
                    (source / "hush.lua").write_text('function source(ctx, state) ctx.emit({ id = 1, summary = "Hush", quiet = true }) return { wait = 60 } end')
                    h("call", input=json.dumps({"tool": "watch", "args": '{"name": "calm", "source": "hush"}', "by": {"harness": "pi", "session": session, "id": "c"}}))
                    w.until(lambda: h("events").endswith("[sent]") and "Hush" in h("events"), 20, "a quiet event does not come")
                    w.wait(2)
                    assert len(log.read_text().splitlines()) == before, "a quiet event woke the agent"
            h("send", "builds", "2:While you were away")
            h.fate(r"away \[(waiting|sent)\]$", 30)
            time.sleep(2)
            assert len(log.read_text().splitlines()) == before
            with Window(h, env, again(session)) as w:
                w.until(heard("While you were away"), 60, "it did not come once the session was open again")
                w.until(lambda: h("events").endswith("[sent]"), 20, "it does not count as sent")
                w.wait(3)
                last = log.read_text().splitlines()[-1]
                assert (last.count("The deploy broke"), last.count("While you were away")) == (1, 1), "it came twice"
        finally: model.kill(); model.wait()
        if agent == "codex":
            known = h.dir / "home/codex-sourcefed.json"
            env, order = known.read_text(), {"tool": "watch", "args": '{"name": "lost"}', "by": {"harness": "codex", "session": "01a2bb06-a994-75c2-b5e0-2a7332f1f049", "id": "c"}}
            h("call", input=json.dumps(order))
            known.write_text(json.dumps([v for v in json.loads(env) if not v.startswith("PATH=")] + ["PATH=/usr/bin:/bin"]))
            h("send", "lost", "1:one"); h.fate(r"one \[new: .*codex: not found")
            known.write_text(env)
            h.fate(r"one \[dropped: .*no rollout found", 20)
            print("ok codex: an event is tried again while codex cannot start, and dropped when its session is gone")
    print(f"ok {agent}: an event wakes a session that is open, after {took:.0f} s, and waits for one that is closed; each comes once")
