"""Screens: what `view` prints and follows, and what a person sees and does in a terminal. It needs tmux.

    python3 lib/tests/screens.py <folder from build.sh>
"""
import atexit, fcntl, json, os, pty, select, shlex, shutil, signal, struct, tempfile, termios, time
from pathlib import Path
from subprocess import DEVNULL, PIPE, Popen, run

from checks import FILES, TODOS, Home


def until(look, want, seconds=15):
    """What `look` gives once `want` is so."""
    end = time.time() + seconds
    while not want(got := look()):
        assert time.time() < end, got
        time.sleep(0.1)
    return got


# A name and a text that give the terminal a title, if they reach it as they are.
ODD = "odd\n\x1b]2;STEERED\x07\x9b1m.txt"
BODY = "body\x1b]2;STEERED\x07\x9b1m\n"


class Screen:
    """A program in a terminal of its own."""

    def __init__(self, env, cwd, *command, size=(90, 24)):
        self.tmux = ["tmux", "-S", tempfile.mktemp(dir="/tmp"), "-f", "/dev/null"]
        self.do("new-session", "-d", "-x", str(size[0]), "-y", str(size[1]), "-c", str(cwd), "env", *(f"{k}={v}" for k, v in env.items()), *command)
        atexit.register(run, [*self.tmux, "kill-server"], capture_output=True)
        self.do("set", "-g", "remain-on-exit", "on")

    def do(self, *args): return run([*self.tmux, *args], check=True, capture_output=True, text=True).stdout
    def text(self): return self.do("capture-pane", "-p")
    def steered(self): return "STEERED" in self.do("display", "-p", "#{pane_title}")
    def keys(self, *keys): self.do("send-keys", *keys)
    def shows(self, *words): return until(self.text, lambda text: all(word in text for word in words))
    def lacks(self, word): return until(self.text, lambda text: word not in text)

    def cursor(self):
        """The line on screen that the cursor is in, up to it and after it; None while it is hidden."""
        x, y, on = map(int, self.do("display", "-p", "#{cursor_x} #{cursor_y} #{cursor_flag}").split())
        line = self.text().split("\n")[y].ljust(x)
        return (line[:x], line[x:]) if on else None

    def at(self, before, after):
        """Waits until the cursor is seen between these two."""
        until(self.cursor, lambda got: got and got[0].endswith(before) and got[1].startswith(after))

    def ended(self):
        until(lambda: self.do("display", "-p", "#{pane_dead}"), lambda dead: dead.strip() == "1")
        self.do("kill-server")

    def click(self, word, which=0):
        """Clicks on `word`, as a terminal tells a program about the mouse. `which` is for a word that is there more than once."""
        lines = self.shows(word).split("\n")
        y = [i for i, line in enumerate(lines) if word in line][which]
        at = f"{lines[y].index(word) + 1};{y + 1}"
        self.do("send-keys", "-l", f"\x1b[<0;{at}M\x1b[<0;{at}m")


def instructions(pid):
    """Instructions retired by one process, where the system says; None where it does not."""
    try:
        import ctypes
        lib = ctypes.CDLL("/usr/lib/libproc.dylib")
    except OSError:
        return None
    lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
    lib.proc_pid_rusage.restype = ctypes.c_int
    got = ctypes.create_string_buffer(296)
    if lib.proc_pid_rusage(pid, 4, got) != 0:
        return None
    return int.from_bytes(got.raw[248:256], "little")


def tall(env, work):
    """A file that is taller and wider than its box."""
    lines = [f"line{n:03}" for n in range(1, 101)]
    lines[43] += "-" * 100 + "end"
    file = work / "tall.txt"
    file.write_text("\n".join(lines))
    s = Screen(env, work, FILES)
    s.click("tall.txt")
    s.shows("line001")
    s.at("  ", "line001")
    s.click("e003"); s.keys("-l", "ZZ")
    s.at("linZZ", "e003")
    s.keys("-N", "40", "Down")
    s.at("line0", "43")
    s.keys("Down"); s.keys("End")
    s.at("-end", "")
    s.click("--end"); s.keys("-l", "YY")
    s.at("-YY", "--")
    s.keys("C-s"); s.shows("wrote tall.txt")
    lines[2], lines[43] = "linZZe003", lines[43].replace("--end", "YY--end")
    assert file.read_text() == "\n".join(lines)
    lines[41] = "theirs"
    file.write_text("\n".join(lines))
    s.keys("Home")
    s.shows("theirs")
    s.at("  ", "line044")
    s.keys("C-r"); s.at("  ", "line044")
    s.keys("-N", "60", "Up")
    s.at("  ", "line001")
    s.keys("C-q")
    s.ended()
    print("ok the cursor starts at the top, goes where a click is, and stays in sight")


def leaving(env, work):
    file = work / "leave.txt"
    file.write_text("kept")
    for key in "C-q", "C-c":
        s = Screen(env, work, FILES)
        s.click("leave.txt"); s.click("kept"); s.keys("-l", "x"); s.shows("(unsaved)")
        s.keys(key); s.shows("Not saved. Press again")
        s.keys("Left"); s.lacks("Not saved")
        s.keys(key); s.shows("Not saved. Press again")
        s.keys(key)
        s.ended()
        s = Screen(env, work, FILES)
        s.click("leave.txt"); s.shows("kept")
        s.keys(key)
        s.ended()
    assert file.read_text() == "kept"
    print("ok unsaved text is left only by pressing twice")


def every_key(env, work):
    """In a terminal that also tells of keys held and let go, and of Ctrl by itself. tmux does not."""
    (work / "a.txt").write_text("kept")
    pid, terminal = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(FILES, [str(FILES)], env)
    fcntl.ioctl(terminal, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 90, 0, 0))
    said = b""

    def hears(word):
        nonlocal said
        end = time.time() + 15
        while word not in said:
            assert select.select([terminal], [], [], max(0, end - time.time()))[0], (word, said)
            said += os.read(terminal, 65536)
        said = said.split(word, 1)[1]

    def press(*keys):
        for key in keys: os.write(terminal, b"\x1b[%su" % key)

    def left(seconds):
        """Whether the program ends in that time. It cannot while nobody reads what it says."""
        end = time.time() + seconds
        while time.time() < end:
            if select.select([terminal], [], [], 0.05)[0]:
                try: os.read(terminal, 65536)
                except OSError: pass
            if os.waitpid(pid, os.WNOHANG)[0]: return True
        return False

    hears(b"\x1b[?u"); os.write(terminal, b"\x1b[?0u")
    hears(b"a.txt"); os.write(terminal, b"\r")
    hears(b"kept"); os.write(terminal, b"x")
    hears(b"(unsaved)"); press(b"113;5")
    hears(b"Not saved")
    # Held, let go, and Ctrl by itself: neither a second press nor another key.
    press(b"113;5:2", b"113;5:3", b"57442;1:3", b"57442;5")
    assert not left(1), "a key held down leaves"
    press(b"113;5")
    assert left(15), "a second press does not leave"
    os.close(terminal)
    print("ok a key held down is one press, and Ctrl alone is none")


def back(env, work):
    (work / "a.txt").write_text("aaa")
    (work / "b.txt").write_text("bbb")
    s = Screen(env, work, FILES)
    s.shows("enter open"); s.lacks("ctrl-s save")
    s.click("a.txt"); s.shows("aaa", "escape files", "ctrl-s save"); s.lacks("enter open")
    s.keys("Escape"); s.shows("enter open"); s.lacks("escape files")
    assert s.cursor() is None
    s.keys("Down"); s.shows("›  b.txt")
    s.keys("Enter"); s.shows("bbb", "escape files")
    s.at("  ", "bbb")
    s.keys("-l", "mine"); s.shows("minebbb", "(unsaved)")
    s.keys("Escape"); s.shows("enter open")
    s.keys("Up"); s.shows("›  a.txt")
    s.keys("Enter"); s.shows("Save first", "minebbb"); s.lacks("aaa")
    s.keys("C-s"); s.shows("wrote b.txt")
    assert (work / "b.txt").read_text() == "minebbb"
    print("ok another file waits until the text is saved")
    s.keys("Enter"); s.shows("aaa"); s.lacks("minebbb")
    s.at("  ", "aaa")
    (work / "a.txt").unlink()
    s.shows("fs_missing")
    s.keys("-l", "z"); s.shows("zaaa")
    s.keys("C-r"); s.lacks("aaa"); s.shows("enter open")
    s.keys("Enter"); s.shows("minebbb", "escape files")
    s.keys("C-q")
    s.ended()
    print("ok escape goes back to the list, and so does a file that is gone")


def asks(env, work):
    """A key with `confirm` runs nothing until the person says yes."""
    shelf = work / "shelf"
    shutil.copytree(Path(__file__).resolve().parent / "fixtures/shelf", shelf, ignore=shutil.ignore_patterns("build"))
    run([str(Path(FILES).parent / "tack"), "build", str(shelf)], env=dict(os.environ, TACK_HOME=str(work / "tack")), check=True, capture_output=True)
    books = work / "shelf.txt"
    books.write_text("Dune\nEmma\n")
    s = Screen(env, work, str(shelf / "build/shelf"))
    s.shows("›  * Dune")
    s.keys("d"); s.shows("Toss Dune? y / n")
    s.keys("n"); s.lacks("Toss Dune?")
    s.keys("d"); s.shows("Toss Dune? y / n")
    assert books.read_text() == "Dune\nEmma\n"
    s.keys("y"); s.shows("tossed Dune")
    assert books.read_text().split() == ["Emma"]
    s.keys("q")
    s.ended()
    print("ok a key that asks waits for a yes")


def helpers(of):
    """The programs that this process started and that still run."""
    said = run(["ps", "-A", "-o", "pid=,ppid=,stat="], check=True, capture_output=True, text=True).stdout
    rows = [line.split() for line in said.splitlines()]
    return [int(pid) for pid, parent, stat in rows if int(parent) == of and not stat.startswith("Z")]


def alive(pid): return run(["ps", "-p", str(pid)], capture_output=True).returncode == 0


def restarted(env, work):
    """The program that tells the screen what to show ends."""
    (work / "notes").mkdir()
    file = work / "notes/kept.txt"
    file.write_text("kept")
    # Beside the real one is a file that says how the next one goes: it can end at once, or leave a mark first.
    bin = work.parent / "again-bin"
    bin.mkdir()
    program, broken, log = bin / "files", bin / "broken", bin / "log"
    shutil.copy2(FILES, program)
    s = Screen(env, work, str(program))
    s.click("notes"); s.click("kept.txt"); s.shows("notes/kept.txt"); s.click("kept", -1); s.keys("End"); s.keys("-l", " mine")
    s.shows("(unsaved)", "kept mine")
    pane = int(s.do("display", "-p", "#{pane_pid}"))
    [first] = helpers(pane)
    # From here on a script starts it, which can fail. Linux would follow a renamed one to its new name.
    shutil.copy2(program, bin / "real")
    script = bin / "script"
    script.write_text(f"#!/bin/sh\necho start >> {shlex.quote(str(log))}\n[ -e {shlex.quote(str(broken))} ] && exit 1\nexec {shlex.quote(str(bin / 'real'))} \"$@\"\n")
    script.chmod(0o755)
    broken.touch()
    script.replace(program)
    os.kill(first, signal.SIGKILL)
    s.shows("files has ended, and is started again", "kept mine", "(unsaved)")
    until(lambda: log.read_text() if log.exists() else "", lambda text: text.count("start") >= 2)
    began, before = time.time(), log.read_text().count("start")
    time.sleep(3)
    assert log.read_text().count("start") - before <= time.time() - began + 1, "it is started without a pause"
    s.keys("-l", "!"); s.shows("kept mine!")
    broken.unlink()
    s.lacks("has ended")
    s.shows("▾ notes", "kept.txt", "kept mine!", "(unsaved)")
    s.keys("C-s"); s.shows("wrote notes/kept.txt"); s.lacks("(unsaved)")
    assert file.read_text() == "kept mine!"
    file.write_text("theirs"); s.shows("theirs")
    print("ok the program behind the screen is started again, and the text is kept")
    [second] = helpers(pane)
    s.keys("C-q")
    s.ended()
    until(lambda: alive(second), lambda on: not on)

    # A save that is under way when it ends is not under way for ever.
    broken.unlink(missing_ok=True)
    s = Screen(env, work, str(program))
    s.click("kept.txt") if "kept.txt" in s.shows("notes") else (s.click("notes"), s.click("kept.txt"))
    s.click("theirs"); s.keys("-l", "a"); s.shows("(unsaved)")
    pane = int(s.do("display", "-p", "#{pane_pid}"))
    [now] = helpers(pane)
    os.kill(now, signal.SIGSTOP)
    s.keys("C-s"); s.keys("-l", "b"); s.shows("ab")
    os.kill(now, signal.SIGKILL)
    s.shows("has ended"); s.lacks("has ended")
    s.keys("C-s"); s.shows("wrote notes/kept.txt"); s.lacks("(unsaved)")
    assert "ab" in file.read_text()

    # Leaving does not wait for the next start.
    [now] = helpers(pane)
    broken.touch()
    os.kill(now, signal.SIGKILL)
    s.shows("has ended")
    began = time.time()
    s.keys("C-q")
    s.ended()
    assert time.time() - began < 1.5, "leaving waits"
    time.sleep(0.5)
    assert not helpers(pane)
    print("ok a save can be tried again, and leaving waits for nothing")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        tmp = str(Path(tmp).resolve())
        d, work = Home(tmp), Path(tmp) / "work"
        (work / "notes").mkdir(parents=True)
        env = {**d.env, "HOME": tmp, "TERM": "xterm-256color"}
        todo = work / "TODO.md"
        todo.write_text('- [x] Buy paint\n- [ ] Call <Key press="x"/> & co\n')

        got = json.loads(run([TODOS, "view"], env=env, cwd=work, check=True, capture_output=True, text=True).stdout)
        kinds = [(e["type"], e["props"].get("text")) for e in got["elements"].values()]
        assert sorted(kinds, key=str) == sorted([("List", None), ("Row", "Buy paint"), ("Row", 'Call <Key press="x"/> & co'), ("Key", None)], key=str), got
        assert not list(d.home.glob("traces/*")), "a look is not a call"
        print("ok text that looks like a key stays text")

        with Popen([TODOS, "view", "--follow"], env=env, cwd=work, stdin=PIPE, stdout=PIPE, text=True) as p:
            assert "Buy paint" in p.stdout.readline()
            # A look may come between emptying the file and writing it, as with any writer that does not rename.
            todo.write_text("- [ ] one\n- [ ] two\n")
            assert any("two" in p.stdout.readline() for _ in range(2)), "a change is told"
            # Replacing the file in one step wakes the view too, as editors do.
            (work / "next").write_text("- [ ] one\n- [ ] two\n- [ ] three\n")
            (work / "next").replace(todo)
            assert "three" in p.stdout.readline(), "a replaced file is told"
            p.stdin.write('{"tool": "finish_todo", "args": {"number": "2"}}\n'); p.stdin.flush()
            said = [json.loads(p.stdout.readline()) for _ in range(2)]
            assert {"said": "finished 2"} in said and any("view" in line for line in said), said
            p.stdin.write('{"tool": "finish_todo", "args": {"number": "9"}}\n'); p.stdin.flush()
            assert "no todo 9" in json.loads(p.stdout.readline())["refused"]
            p.stdin.write('{"tool": "finish_todo", "args": {"number": "1,\\"number\\":1"}}\n'); p.stdin.flush()
            assert "number is not the right kind" in json.loads(p.stdout.readline())["refused"], "a value adds an argument"
            p.stdin.close()
            assert p.wait(10) == 0
        assert todo.read_text() == "- [ ] one\n- [x] two\n- [ ] three\n"
        print("ok one program tells of each change, and runs a tool for each key")

        for given in (DEVNULL, open(todo)):
            assert run([TODOS, "view", "--follow"], env=env, cwd=work, stdin=given, capture_output=True, timeout=10).returncode == 0
        print("ok a program with no more to read ends, also when what it reads is not a pipe")

        s = Screen(env, work, TODOS)
        s.shows("Todos", "› ", "one", "f finish", "q quit")
        s.keys("f")
        s.shows("finished 1")
        assert todo.read_text() == "- [x] one\n- [x] two\n- [ ] three\n"
        todo.write_text("- [ ] one\n- [ ] later\n")
        s.shows("later")
        s.click("later")
        s.keys("f")
        s.shows("finished 2")
        assert todo.read_text() == "- [ ] one\n- [x] later\n"
        s.keys("q")
        s.ended()
        print("ok a list in a terminal, by key and by mouse")

        (work / "a.txt").write_text("first\n\tline\n")
        (work / "notes/ideas.md").write_text("paint")
        (work / "dos.txt").write_bytes(b"left\r\nright\r\n")
        s = Screen(env, work, FILES)
        assert "ideas.md" not in s.shows("a.txt", "▸ notes", "Choose a file")
        s.click("notes")
        s.click("ideas.md")
        s.shows("notes/ideas.md", "paint")
        s.click("paint")
        s.keys("End"); s.keys("-l", " it"); s.shows("(unsaved)")
        s.keys("C-s")
        s.shows("wrote notes/ideas.md")
        assert (work / "notes/ideas.md").read_text() == "paint it"
        (work / "notes/ideas.md").write_text("an agent's")
        s.shows("an agent's")
        s.keys("-l", "mine "); s.shows("(unsaved)")
        (work / "notes/ideas.md").write_text("theirs")
        s.shows("Changed outside")
        s.keys("C-s"); s.shows("has other text by now")
        assert (work / "notes/ideas.md").read_text() == "theirs"
        s.keys("C-r"); s.shows("theirs")
        s.click("a.txt")
        assert "(unsaved)" not in s.shows("first", "line")
        s.click("dos.txt")
        assert "(unsaved)" not in s.shows("left", "right")
        s.click("left"); s.keys("-l", "x"); s.shows("(unsaved)"); s.keys("C-s"); s.shows("wrote dos.txt")
        assert (work / "dos.txt").read_bytes().count(b"\r\n") == 2, (work / "dos.txt").read_bytes()
        (work / ODD).write_text(BODY)
        s.click("odd "); s.shows("body")
        assert not s.steered()
        s.click("body"); s.keys("-l", "x"); s.shows("(unsaved)"); s.keys("C-s"); s.shows("wrote odd ")
        assert (work / ODD).read_text().replace("x", "", 1) == BODY and not s.steered(), (work / ODD).read_bytes()
        s.keys("C-q")
        s.ended()
        print("ok what a file is called, and what is in it, steers no terminal")
        print("ok files: open, change and save, and nobody's text is lost")

        for part in tall, leaving, every_key, back, asks, restarted:
            folder = Path(tmp) / part.__name__
            folder.mkdir()
            part(env, folder)

        # Nothing moving means no frames, not a frame every tick. On a system that counts instructions, an idle
        # screen that still redraws every 250 ms spends much more than one waiting on the pipe.
        s = Screen(env, work, TODOS)
        s.shows("Todos", "q quit")
        pane = int(s.do("display", "-p", "#{pane_pid}").strip())
        time.sleep(0.3)
        before = instructions(pane)
        if before is not None:
            time.sleep(3)
            after = instructions(pane)
            assert after is not None and after - before < 700_000, ("the screen redrew while idle", after - before)
            print("ok the terminal screen draws nothing while nothing changes")
        s.keys("q")
        s.ended()

        # A key's tool runs once: the program already running says what the tool is, then one new program calls it.
        again = Path(tmp) / "again"
        again.mkdir()
        program, real, log = again / "todos", again / "real", again / "started"
        shutil.copy2(TODOS, program)
        program.chmod(0o755)
        work = Path(tmp) / "again-work"
        work.mkdir()
        (work / "TODO.md").write_text("- [ ] one\n")
        s = Screen(env, work, str(program))
        s.shows("Todos", "one")
        # The script takes the place of the program that runs. Linux would follow a renamed one to its new name.
        shutil.copy2(program, real)
        script = again / "script"
        script.write_text("#!/bin/sh\nprintf '%s\\n' \"$*\" >> " + shlex.quote(str(log)) + "\nexec " + shlex.quote(str(real)) + " \"$@\"\n")
        script.chmod(0o755)
        script.replace(program)
        s.keys("f")
        s.shows("finished 1")
        end = time.time() + 5
        while time.time() < end and not (log.exists() and "call" in log.read_text()):
            time.sleep(0.05)
        started = log.read_text().splitlines() if log.exists() else []
        assert "call" in started and "describe" not in started, started
        s.keys("q")
        s.ended()
        print("ok a key starts the program once")
