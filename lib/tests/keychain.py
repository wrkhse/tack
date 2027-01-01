"""Tokens in macOS Keychain: a plugin's key comes from there, only curl is given it, and it is never shown or written down.

    python3 lib/tests/keychain.py <folder from build.sh>

Each home has its own keychain file in its scratch folder, named in TACK_KEYCHAIN, so the person's own Keychain is never
read or changed, nor the list of keychains searched. With TACK_KEYCHAIN=none, as off macOS, tokens stay in files.
"""
import fcntl, json, os, platform, sys, tempfile, threading, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from subprocess import PIPE, Popen, run

OUT = Path(sys.argv[1]).resolve()
SECRET, OTHER = "kc-sekret-7654321", "kc-other-1234567"
MAC = platform.system() == "Darwin"
RULE = 'function tool_after(ctx, call) local ok, p = pcall(ctx.judge, "is it risky?", call.input.command) if ok then return "judged " .. p end end'


class Model(BaseHTTPRequestHandler):
    """A model that finds everything 0.9 likely, and keeps the key it was given."""
    keys, slow, asking = [], 0, threading.Event()

    def do_POST(self):
        self.rfile.read(int(self.headers["content-length"]))
        Model.keys.append(self.headers["authorization"])
        Model.asking.set()
        time.sleep(Model.slow)
        said = json.dumps({"answers": {"q": {"noul": 0.9}}}).encode()
        self.send_response(200); self.send_header("content-length", str(len(said))); self.end_headers()
        self.wfile.write(said)

    def log_message(self, *_): pass


class Place(BaseHTTPRequestHandler):
    """An OTLP server that keeps what it is sent."""
    got = []

    def do_POST(self):
        Place.got.append((self.headers["authorization"], self.rfile.read(int(self.headers["content-length"])).decode()))
        self.send_response(200); self.end_headers(); self.wfile.write(b"{}")

    def log_message(self, *_): pass


def serve(handler):
    server = ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


class Home:
    def __init__(self, tmp, model, keychain=MAC):
        self.dir = Path(tmp).resolve()
        self.at, self.chain = self.dir / "tack", self.dir / "own.keychain"
        (self.dir / "config/chauffeur/tools").mkdir(parents=True)
        (self.dir / "config/chauffeur/tools/judge.lua").write_text(RULE)
        self.at.mkdir()
        (self.at / "model.json").write_text(json.dumps({"api": "systemone", "url": f"http://127.0.0.1:{model.server_port}"}))
        self.env = {"HOME": str(self.dir), "XDG_CONFIG_HOME": str(self.dir / "config"), "TACK_HOME": str(self.at), "PATH": os.environ["PATH"],
                    "TACK_KEYCHAIN": str(self.chain) if keychain else "none"}
        if keychain: run(["security", "create-keychain", "-p", "x", self.chain], check=True)

    def __call__(self, program, *args, given="", code=0):
        got = run([OUT / program, *args], input=given, env=self.env, cwd=self.dir, capture_output=True, text=True, timeout=60)
        assert got.returncode == code, got
        return got.stdout + got.stderr

    def hook(self, command):
        return json.loads(self("chauffeur", "hook", "opencode", "after", given=json.dumps({"tool": "shell", "folder": str(self.dir), "session": "s", "input": {"command": command}})))

    def held(self, name):
        got = run(["security", "find-generic-password", "-s", "tack", "-a", name, "-w", self.chain], capture_output=True, text=True)
        return got.stdout.strip() if got.returncode == 0 else None

    def anywhere(self, text):
        return [str(f) for f in self.dir.rglob("*") if f.is_file() and f != self.chain and text.encode() in f.read_bytes()]

    def close(self):
        if self.chain.exists(): run(["security", "delete-keychain", self.chain], check=True)


def keychain(h):
    (h.at / "tokens").mkdir(mode=0o700)
    (h.at / "tokens/model").write_text("old\n")
    h("tack", "token", "model", given=SECRET + "\n")
    assert h.held("model") == SECRET and not (h.at / "tokens/model").exists(), "the token is in Keychain, and only there"
    assert h("tack", "token") == "model  Keychain\n"
    assert h.hook("make a")["tell"] == "judged 0.9" and Model.keys[-1] == f"Bearer {SECRET}", Model.keys
    assert not h.anywhere(SECRET), h.anywhere(SECRET)
    print("ok a key only in Keychain reaches the model, and no file has it")

    Model.slow, _ = 2, Model.asking.clear()
    hook = Popen([OUT / "chauffeur", "hook", "opencode", "after"], stdin=PIPE, stdout=PIPE, env=h.env, cwd=h.dir, text=True)
    hook.stdin.write(json.dumps({"tool": "shell", "folder": str(h.dir), "session": "s", "input": {"command": "make b"}})); hook.stdin.close()
    assert Model.asking.wait(20), "the model is asked"
    seen = run(["ps", "-axEww", "-o", "pid=,command="], capture_output=True, text=True).stdout
    assert "--config -" in seen and f"TACK_HOME={h.at}" in seen, "curl and the hook were seen, with their environment, while they waited"
    assert SECRET not in seen, "neither the arguments nor the environment of any program have it"
    assert "judged 0.9" in hook.stdout.read() and hook.wait() == 0
    Model.slow = 0
    print("ok while the model thinks, no program's arguments or environment hold the key")

    h.hook(f"echo {SECRET}")
    for args in ["logs"], ["logs", "--json"], ["logs", "--full"]:
        shown = h("tack", *args)
        assert SECRET not in shown and "[model]" in shown, (args, shown)
    print("ok logs hides a token from Keychain by its name")


def sends(h):
    place = serve(Place)
    h("tack", "token", "otel", given=OTHER)
    (h.at / "traces.json").write_text(json.dumps({"send": [{"to": "otlp", "url": f"http://127.0.0.1:{place.server_port}", "token": "otel"}]}))
    h.hook("echo sent")
    end = time.time() + 20
    while not Place.got: assert time.time() < end, "the spans arrive"; time.sleep(0.2)
    assert Place.got[0][0] == f"Bearer {OTHER}", Place.got[0][0]
    assert not any(s in body for _, body in Place.got for s in (SECRET, OTHER)), "what is sent has neither token"
    (h.at / "traces.json").unlink()
    with open(h.at / "traces/send.lock") as lock:
        while True:
            try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB); break
            except BlockingIOError: assert time.time() < end + 20, "the sender ends"; time.sleep(0.2)
    place.shutdown(); place.server_close()
    print("ok the sender gives curl a token from Keychain, and sends neither")


def removes(h):
    asked = len(Model.keys)
    h("tack", "token", "model", "--remove")
    assert h.held("model") is None and h("tack", "token") == "otel  Keychain\n"
    assert h.hook("make c")["tell"] == "" and len(Model.keys) == asked, "without its key the model is not asked"
    assert "there is no token model" in h("tack", "token", "model", "--remove", code=1)
    assert "standard input" in h("tack", "token", "model", code=1) and "one line" in h("tack", "token", "model", given="a\x01b", code=1)
    assert "lowercase" in h("tack", "token", "../x", given="a", code=1)
    print("ok a token taken away is refused, and one is only taken from standard input")


def files(h):
    """As on Linux: the token stays in a file only the person can read, and curl reads it itself."""
    h("tack", "token", "model", given=SECRET)
    token = h.at / "tokens/model"
    assert token.read_text() == SECRET + "\n" and token.stat().st_mode & 0o777 == 0o600 and token.parent.stat().st_mode & 0o777 == 0o700
    assert h("tack", "token") == f"model  {token}\n" and not (h.at / "keychain").exists()
    assert h.hook("make d")["tell"] == "judged 0.9" and Model.keys[-1] == f"Bearer {SECRET}"
    h("tack", "token", "model", "--remove")
    assert not token.exists()
    print("ok without Keychain a token is a private file that curl reads")


if __name__ == "__main__":
    before = run(["security", "list-keychains"], capture_output=True, text=True).stdout if MAC else ""
    model = serve(Model)
    if MAC:
        with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
            h = Home(tmp, model)
            try:
                for part in keychain, sends, removes: part(h)
            finally: h.close()
    else: print("skipped Keychain, which is macOS only")
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp: files(Home(tmp, model, keychain=False))
    model.shutdown()
    if MAC: assert run(["security", "list-keychains"], capture_output=True, text=True).stdout == before, "the keychains searched are as they were"
