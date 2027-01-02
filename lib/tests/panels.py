"""Screens inside the real agents, each in a terminal of its own with a scratch home: what a person sees, types and clicks.

    python3 lib/tests/panels.py <folder from build.sh> [opencode | claude | pi ...]

It needs tmux and the agents themselves. No account is used, and no model is asked.
"""
import base64, json, os, re, shutil, signal, sys, tempfile, time, urllib.request
from pathlib import Path
from subprocess import DEVNULL, PIPE, STDOUT, Popen, run

names = sys.argv[2:] or ["opencode", "claude", "pi"]
sys.argv = sys.argv[:2]
from checks import FILES, TODOS, Home
from places import machine
from probe import built
from screens import BODY, ODD, Screen, until

TACK = str(Path(FILES).parent / "tack")
FIXTURE = Path(__file__).resolve().parent / "fixtures/shelf"


def settle(home, agent):
    """A home with three plugins installed, two folders to work in, and one on another machine."""
    for folder in "one/notes", "two", "config/opencode", "state", "cache", "data", "tmp", "claude", "pi": (home / folder).mkdir(parents=True)
    env = dict(Home(home).env, HOME=str(home), SHELL="/bin/sh", TERM="xterm-256color", COLORTERM="truecolor", TMPDIR=str(home / "tmp"), PATH=f"{home}/bin:{os.environ['PATH']}", CLAUDE_CONFIG_DIR=str(home / "claude"), PI_CODING_AGENT_DIR=str(home / "pi"),
               **{f"XDG_{k.upper()}_HOME": str(home / k) for k in ("config", "state", "cache", "data")})
    shutil.copytree(FIXTURE, home / "shelf", ignore=shutil.ignore_patterns("build"))
    run([TACK, "build", str(home / "shelf")], env=dict(os.environ, TACK_HOME=str(home / "tack-build")), check=True, capture_output=True)
    for program in TODOS, FILES, str(home / "shelf/build/shelf"): run([program, "install", agent], env=env, cwd=home, check=True, capture_output=True)
    site = machine(home, "me@studio.example.com")
    (site / "TODO.md").write_text("- [ ] mend the roof\n")
    run([TODOS, "install", agent, "--on", f"me@studio.example.com:{site}", "--as", "studio"], env=env, cwd=home, check=True, capture_output=True)
    (home / "one/TODO.md").write_text("- [ ] milk\n- [ ] bread\n- [x] eggs\n")
    (home / "one/shelf.txt").write_text("Dune\nEmma\n")
    (home / "one/notes/ideas.md").write_bytes(b"\tan idea\r\n")
    (home / "one" / ODD).write_text(BODY)
    (home / "two/TODO.md").write_text("- [ ] paint\n")
    return env


def following(home):
    """The programs of this home that a panel has running."""
    said = run(["ps", "ax", "-o", "command"], capture_output=True, text=True).stdout
    return [line for line in said.split("\n") if str(home) in line and "view --follow" in line]


def odd(s, home, save):
    """The box of a file with what would steer a terminal is open; what is typed there changes nothing else."""
    s.click("body"); s.keys("-l", "x"); s.shows("(unsaved)"); save(); s.shows("wrote odd ")
    text = (home / "one" / ODD).read_text()
    assert text.replace("x", "", 1) == BODY and not s.steered(), text


def gone(s, word): until(s.text, lambda text: word not in text)


def opencode(home, env):
    # Another plugin, since only those can change tabs by name.
    turn = home / "config/opencode/plugins/turn/tui.tsx"
    turn.parent.mkdir(parents=True)
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    (home / "config/opencode/opencode.json").write_text('{"update": "disable"}')
    with Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True, text=True) as server:
        try:
            url = next(found[1] for line in server.stdout if (found := re.search(r"listening on (http:\S+)", line)))
            def session(folder):
                head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}
                body = json.dumps({"title": folder, "location": {"directory": str(home / folder)}}).encode()
                with urllib.request.urlopen(urllib.request.Request(url + "/api/session", body, head), timeout=30) as got: return json.load(got)["data"]["id"]
            one, two = session("one"), session("two")
            commands = ", ".join(f'{{ id: "turn.{n}", title: "turn-{n}", palette: true, slash: {{ name: "turn-{n}" }}, run: () => void ctx.ui.tabs.focus("{i}") }}' for n, i in (("one", one), ("two", two)))
            turn.write_text(f'export default {{ id: "turn.tui", setup(ctx) {{ ctx.keymap.layer(() => ({{ mode: "global", commands: [{commands}] }})); }} }};\n')
            s = Screen(env, home / "one", "opencode", "--server", url, "--session", one, size=(150, 40))
            def slash(name):
                s.keys("-l", "/" + name)
                s.shows("/" + name)
                until(s.text, lambda text: text.count(name) > 1)
                s.keys("Enter")

            s.shows("• milk", "• bread")
            assert "eggs" not in s.text(), "what is done is not in the sidebar"
            slash("turn-two")
            s.shows("• paint")
            gone(s, "milk")
            (home / "two/TODO.md").write_text("- [ ] paint\n- [ ] brushes\n")
            s.shows("• brushes")
            slash("todos")
            s.shows("› paint", "f finish")
            s.keys("f")
            s.shows("finished 1")
            assert (home / "two/TODO.md").read_text() == "- [x] paint\n- [ ] brushes\n" and "- [ ] milk" in (home / "one/TODO.md").read_text()
            s.keys("Escape")
            gone(s, "finished 1")
            slash("turn-one")
            s.shows("• milk")
            print("ok opencode: each tab shows and changes its own folder")

            slash("shelf")
            s.shows("Books to read", "› * Dune late", "Pages: 4")
            s.click("* Emma", -1)
            s.shows("› * Emma late")
            s.keys("d")
            s.shows("Toss Emma?", "y yes")
            s.keys("n")
            gone(s, "Toss Emma?")
            s.click("d toss")
            s.click("y yes")
            s.shows("tossed Emma", "› * Dune")
            assert (home / "one/shelf.txt").read_text() == "Dune"
            s.keys("Escape")
            gone(s, "tossed Emma")
            print("ok opencode: a list by mouse, and nothing is lost without a yes")

            slash("todos-studio")
            s.shows("Todos on studio", "› mend the roof", "f finish")
            s.keys("f")
            s.shows("finished 1")
            assert (home / "machines/me@studio.example.com/my site/TODO.md").read_text() == "- [x] mend the roof\n"
            s.keys("Escape")
            gone(s, "finished 1")
            print("ok opencode: a screen of a folder on another machine")

            slash("files")
            s.shows("Choose a file", "▸ notes")
            s.click("▸ notes")
            s.click("ideas.md")
            assert "(unsaved)" not in s.shows("notes/ideas.md", "an idea")
            s.click("an idea")
            s.keys("End"); s.keys("-l", " of mine")
            s.shows("(unsaved)", " of mine")
            s.keys("Escape")
            s.shows("enter open")
            s.keys("C-p"); s.shows("Search commands"); s.keys("-l", "turn-two"); gone(s, "Switch model"); s.keys("Enter")
            gone(s, "(unsaved)")
            slash("turn-one")
            slash("files")
            s.shows("(unsaved)", " of mine")
            s.keys("C-s")
            s.shows("wrote notes/ideas.md")
            assert "(unsaved)" not in s.text() and (home / "one/notes/ideas.md").read_bytes() == b"\tan idea\r\n of mine"
            s.click("  ideas.md")
            s.shows("ctrl-s save")
            s.keys("-l", "x"); s.shows("(unsaved)")
            (home / "one/notes/ideas.md").write_text("theirs")
            s.shows("Changed outside")
            s.keys("C-s"); s.shows("has other text by now")
            s.keys("C-r"); s.shows("theirs")
            assert (home / "one/notes/ideas.md").read_text() == "theirs" and "(unsaved)" not in s.text()
            s.click("  odd "); s.shows("body")
            odd(s, home, lambda: s.keys("C-s"))
            print("ok opencode: files in a panel, and typed text outlives another tab")
        finally:
            os.killpg(server.pid, signal.SIGKILL)
    s.do("kill-server")
    until(lambda: following(home), lambda left: not left)


def claude(home, env):
    trusted = {str(home / folder): {"hasTrustDialogAccepted": True, "hasCompletedProjectOnboarding": True} for folder in ("one", "two")}
    (home / "claude/.claude.json").write_text(json.dumps({"hasCompletedOnboarding": True, "theme": "dark", "customApiKeyResponses": {"approved": ["dummy"], "rejected": []}, "projects": trusted}))
    env = dict(env, ANTHROPIC_BASE_URL="http://127.0.0.1:9", ANTHROPIC_API_KEY="dummy", CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_AUTOUPDATER="1")
    checked = run(["claude", "plugin", "validate", str(home / "claude/skills/shelf")], env=env, capture_output=True, text=True)
    assert checked.returncode == 0, checked.stdout
    s = Screen(env, home / "one", "claude", size=(150, 40))
    s.shows("❯", "auto mode")

    def slash(name):
        s.keys("-l", "/" + name)
        s.shows("/" + name, name.replace("-", "_") + ": its screen")
        s.keys("Enter")

    slash("shelf")
    s.shows("Books to read", "› * Dune late", "Pages: 4")
    s.keys("Down")
    s.shows("› * Emma late")
    s.keys("d")
    s.shows("Toss Emma?", "y: yes")
    s.keys("n")
    gone(s, "Toss Emma?")
    (home / "one/shelf.txt").write_text("Dune\nEmma\nUlysses\n")
    s.shows("Ulysses")
    s.keys("d"); s.shows("Toss Emma?"); s.keys("y")
    s.shows("tossed Emma")
    assert (home / "one/shelf.txt").read_text().split() == ["Dune", "Ulysses"]
    s.keys("Escape")
    gone(s, "Books to read")
    until(lambda: following(home), lambda left: not left)
    print("ok claude: a list by key, and its program ends with the pane")

    slash("todos-studio")
    s.shows("Todos on studio", "› mend the roof", "f: finish")
    s.keys("f")
    s.shows("finished 1")
    assert (home / "machines/me@studio.example.com/my site/TODO.md").read_text() == "- [x] mend the roof\n"
    s.keys("Escape")
    gone(s, "finished 1")
    print("ok claude: a screen of a folder on another machine")

    slash("files")
    s.shows("Choose a file", "▸ notes")
    s.keys("Down"); s.keys("Enter"); s.shows("▾ notes", "ideas.md")
    s.keys("Down"); s.keys("Enter")
    assert "(unsaved)" not in s.shows("notes/ideas.md", "an idea")
    s.shows("⏎ save")
    s.keys("End"); s.keys("-l", " of mine")
    s.shows("(unsaved)", " of mine")
    s.keys("Escape")
    gone(s, "(unsaved)")
    slash("files")
    s.shows("(unsaved)", " of mine")
    s.click("s: save")
    s.shows("wrote notes/ideas.md")
    assert "(unsaved)" not in s.text() and (home / "one/notes/ideas.md").read_bytes() == b"\tan idea\r\n of mine"
    s.click("  ideas.md")
    s.click("an idea"); s.shows("⏎ save"); s.keys("-l", "x"); s.shows("(unsaved)")
    (home / "one/notes/ideas.md").write_text("theirs")
    s.shows("Changed outside")
    s.click("s: save"); s.shows("has other text by now")
    s.click("r: undo"); s.shows("theirs")
    assert (home / "one/notes/ideas.md").read_text() == "theirs" and "(unsaved)" not in s.text()
    s.click("  odd "); s.shows("body")
    odd(s, home, lambda: s.click("s: save"))
    s.keys("Escape")
    gone(s, "body")
    s.do("kill-server")
    until(lambda: following(home), lambda left: not left)
    print("ok claude: files in a pane, and typed text outlives it")


def pi(home, env):
    s = Screen(dict(env, PI_OFFLINE="1"), home / "one", "pi", "--offline", "--no-session", size=(150, 40))
    s.shows("Todos:", "milk", "bread")
    assert "eggs" not in s.text(), "what is done is not above the prompt"
    (home / "one/TODO.md").write_text("- [ ] milk\n- [ ] rice\n")
    s.shows("Todos:", "rice")

    def slash(name):
        s.keys("-l", "/" + name)
        s.shows("/" + name, name.replace("-", "_") + ": its screen")
        s.keys("Enter")

    slash("shelf")
    s.shows("Books to read", "› * Dune late", "Pages: 4")
    s.keys("Down")
    s.shows("› * Emma late")
    s.keys("d")
    s.shows("Toss Emma?", "y yes")
    s.keys("n")
    gone(s, "Toss Emma?")
    s.click("* Dune", -1); s.shows("› * Dune late")
    s.click("* Emma", -1); s.shows("› * Emma late")
    s.click("d toss"); s.click("y yes")
    s.shows("tossed Emma")
    assert (home / "one/shelf.txt").read_text() == "Dune"
    s.keys("Escape")
    gone(s, "tossed Emma")
    print("ok pi: a line above the prompt, and a list by key and by mouse")

    slash("todos-studio")
    s.shows("Todos on studio", "› mend the roof", "f finish")
    s.keys("f")
    s.shows("finished 1")
    assert (home / "machines/me@studio.example.com/my site/TODO.md").read_text() == "- [x] mend the roof\n"
    s.keys("Escape")
    gone(s, "finished 1")
    print("ok pi: a screen of a folder on another machine")

    slash("files")
    s.shows("Choose a file", "▸ notes")
    s.click("▸ notes")
    s.click("ideas.md")
    assert "(unsaved)" not in s.shows("notes/ideas.md", "an idea", "escape files")
    s.click("an idea")
    s.keys("End"); s.keys("-l", " of mine"); s.keys("Enter"); s.keys("Tab"); s.keys("-l", "more")
    s.shows("(unsaved)", " of mine", "more")
    s.keys("Escape"); s.shows("enter open")
    s.keys("Escape"); gone(s, "(unsaved)")
    slash("files")
    s.shows("(unsaved)", " of mine")
    s.keys("C-s")
    s.shows("wrote notes/ideas.md")
    assert "(unsaved)" not in s.text() and (home / "one/notes/ideas.md").read_bytes() == b"\tan idea of mine\r\n\tmore\r\n", (home / "one/notes/ideas.md").read_bytes()
    s.click("an idea"); s.keys("-l", "x"); s.shows("(unsaved)")
    (home / "one/notes/ideas.md").write_text("theirs")
    s.shows("Changed outside")
    s.keys("C-s"); s.shows("has other text by now")
    s.keys("C-r"); s.shows("theirs")
    assert (home / "one/notes/ideas.md").read_text() == "theirs" and "(unsaved)" not in s.text()
    s.click("  odd "); s.shows("body")
    odd(s, home, lambda: s.keys("C-s"))
    print("ok pi: files, with their tabs, and typed text outlives the screen")

    s.click("  ideas.md"); s.click("theirs"); s.keys("End"); s.keys("-l", " and mine"); s.shows("(unsaved)")
    s.keys("Escape"); s.shows("enter open")
    s.keys("Escape"); gone(s, "(unsaved)")
    for name, done in ("new", "New session started"), ("reload", "Reloaded"):
        s.keys("-l", "/" + name); s.shows("/" + name)
        s.keys("Enter"); s.shows(done, "Todos:")
        slash("files")
        s.shows("(unsaved)", "theirs and mine")
        s.keys("Escape"); gone(s, "(unsaved)")
    assert (home / "one/notes/ideas.md").read_text() == "theirs"
    s.keys("C-d")
    s.ended()
    until(lambda: following(home), lambda left: not left)
    print("ok pi: typed text outlives a new session and a reload, and no program outlives Pi")


def opencode_session(home, env):
    """Two sessions of one folder: the sidebar and `/probe` are in the one that shows."""
    turn = home / "config/opencode/plugins/turn/tui.tsx"
    turn.parent.mkdir(parents=True)
    env = dict(env, OPENCODE_DB=str(home / "opencode.sqlite"), OPENCODE_PASSWORD="test")
    (home / "config/opencode/opencode.json").write_text('{"update": "disable"}')
    with Popen(["opencode", "serve", "--hostname", "127.0.0.1", "--port", "0"], env=env, cwd=home, stdin=DEVNULL, stdout=PIPE, stderr=STDOUT, start_new_session=True, text=True) as server:
        try:
            url = next(found[1] for line in server.stdout if (found := re.search(r"listening on (http:\S+)", line)))
            head = {"Authorization": "Basic " + base64.b64encode(b"opencode:test").decode(), "Content-Type": "application/json"}

            def session(title):
                body = json.dumps({"title": title, "location": {"directory": str(home / "one")}}).encode()
                with urllib.request.urlopen(urllib.request.Request(url + "/api/session", body, head), timeout=30) as got: return json.load(got)["data"]["id"]

            first, second = session("first"), session("second")
            goes = {"first": f'ctx.ui.tabs.focus("{first}")', "second": f'ctx.ui.tabs.focus("{second}")', "home": 'ctx.ui.router.navigate({ type: "home" })'}
            commands = ", ".join(f'{{ id: "turn.{n}", title: "turn-{n}", palette: true, slash: {{ name: "turn-{n}" }}, run: () => void {go} }}' for n, go in goes.items())
            turn.write_text(f'export default {{ id: "turn.tui", setup(ctx) {{ ctx.keymap.layer(() => ({{ mode: "global", commands: [{commands}] }})); }} }};\n')
            s = Screen(env, home / "one", "opencode", "--server", url, "--session", first, size=(190, 40))

            def slash(name):
                s.keys("-l", "/" + name)
                s.shows("/" + name)
                until(s.text, lambda text: text.count(name) > 1)
                s.keys("Enter")

            # The sidebar cuts the middle out of a long line.
            def beside(session): return session[-10:]

            s.shows(beside(first))
            slash("turn-second")
            s.shows(beside(second))
            gone(s, beside(first))
            slash("probe")
            s.shows("› in opencode:" + second)
            s.keys("Escape")
            gone(s, "› in")
            slash("turn-first")
            s.shows(beside(first))
            slash("turn-home")
            gone(s, beside(first))
            slash("probe")
            s.shows("› no session")
            print("ok opencode: a screen knows its session in each tab, and has none at home")
        finally:
            os.killpg(server.pid, signal.SIGKILL)
    s.do("kill-server")
    until(lambda: following(home), lambda left: not left)


def pi_session(home, env):
    s = Screen(dict(env, PI_OFFLINE="1"), home / "one", "pi", "--offline", size=(150, 40))

    def above():
        return re.search(r"Probe: +\S* *in pi:(\S+)", until(s.text, lambda text: "in pi:" in text))[1]

    first = above()
    s.keys("-l", "/new"); s.shows("/new"); s.keys("Enter"); s.shows("New session started")
    gone(s, first)
    second = above()
    s.keys("-l", "/probe"); s.shows("/probe", "probe: its screen"); s.keys("Enter")
    s.shows("› in pi:" + second)
    s.keys("Escape"); gone(s, "› in")
    s.keys("C-d")
    s.ended()
    until(lambda: following(home), lambda left: not left)
    print("ok pi: a screen knows its session, also after /new")


def probed(home, agent):
    """A home with only the plugin that shows its session."""
    for folder in "one", "config/opencode", "state", "cache", "data", "tmp", "pi": (home / folder).mkdir(parents=True)
    env = dict(Home(home).env, HOME=str(home), SHELL="/bin/sh", TERM="xterm-256color", COLORTERM="truecolor", TMPDIR=str(home / "tmp"), PI_CODING_AGENT_DIR=str(home / "pi"),
               **{f"XDG_{k.upper()}_HOME": str(home / k) for k in ("config", "state", "cache", "data")})
    run([built(home), "install", agent], env=env, cwd=home, check=True, capture_output=True)
    return env


for agent in names:
    with tempfile.TemporaryDirectory(dir="/tmp", ignore_cleanup_errors=True) as tmp:
        home = Path(tmp).resolve()
        globals()[agent](home, settle(home, agent))
    if agent == "claude": continue
    with tempfile.TemporaryDirectory(dir="/tmp", ignore_cleanup_errors=True) as tmp:
        home = Path(tmp).resolve()
        globals()[agent + "_session"](home, probed(home, agent))
