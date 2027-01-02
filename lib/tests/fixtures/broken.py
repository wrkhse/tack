"""Stands in for a plugin's program that breaks the rules of asking the agent. The word in broken.txt says how."""
import json, os, sys, time
from pathlib import Path

here = Path(__file__).parent
how = (here / "broken.txt").read_text()
# Only on_before breaks; the real program does the rest.
if sys.argv[1:2] != ["hook"] or "before" not in sys.argv: os.execv(here / "asker", ["asker", *sys.argv[1:]])


def say(text):
    sys.stdout.write(text + "\n")
    sys.stdout.flush()


sys.stdin.readline()
if how == "malformed":
    say('{"ask": nonsense')
    say('{"ask":1,')
    sys.stdin.read()
elif how == "unknown":
    got = []
    for what in "constructor", "switch", None:
        say(json.dumps({"ask": 1, "what": what, "args": None}, separators=(",", ":")))
        got.append(json.loads(sys.stdin.readline())["refused"]["code"])
    say(json.dumps({"tell": " ".join(got)}))
elif how == "late":
    say('{"tell":"in time"}')
    say('{"ask":2,"what":"models","args":{}}')
    (here / "late.txt").write_text(repr(sys.stdin.read()))
elif how == "silent":
    time.sleep(600)
elif how == "dies":
    say('{"ask":1,"what":"models","args":{}}')
    os._exit(3)
