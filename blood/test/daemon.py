"""`tack serve` with a home of its own, for the tests of rules and monitors."""
import os, sys
from pathlib import Path
from subprocess import DEVNULL, PIPE, Popen

BIN = str(Path(sys.argv[1]).resolve() / "tack")


class Daemon:
    def __init__(self, home):
        self.home = Path(home) / "tack"
        self.env = {"TACK_HOME": str(self.home), "PATH": os.environ["PATH"]}
        self.start()

    def start(self):
        self.p = Popen([BIN, "serve"], env=self.env, stdout=DEVNULL, stderr=PIPE, text=True)
        said = ""
        while "ready at" not in said:
            line = self.p.stderr.readline()
            assert line, said
            said += line

    def stop(self):
        self.p.kill()
        self.p.wait()
        self.p.stderr.close()
