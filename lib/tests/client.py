"""The TypeScript that `PLUGIN client` writes: it type-checks, and its calls give what an agent's give, trace and all.

    python3 lib/tests/client.py <folder from build.sh>
"""
import json, shutil, sys, tempfile
from pathlib import Path
from subprocess import run
from checks import FILES, TODOS, Client, Home

# The same calls as an agent makes them below, one refused by the workspace and one by the arguments, two at once.
USE = """
import { Files, Refused } from "./files.ts";
import { Todos } from "./todos.ts";

const files = new Files({ program: process.env.FILES });
const todos = new Todos({ program: process.env.TODOS });
const said: unknown[] = [];
const keep = (call: Promise<string>) => call.then((text) => said.push([null, text]), (e: Refused) => said.push([e instanceof Refused && e.code, e.message]));
await keep(files.writeFile({ path: "a.txt", content: "α\\nβ\\n" }));
await keep(files.readTextFile({ path: "a.txt", head: 1 }));
await keep(files.readTextFile({ path: "../out" }));
await keep(files.readTextFile({ path: "a.txt", head: 1, tail: 1 }));
await Promise.all([keep(todos.addTodo({ text: "milk" })), keep(todos.addTodo({ text: "eggs" }))]);
await keep(todos.listTodos());
await Promise.all([files.close(), todos.close()]);
await keep(new Files({ program: "./nowhere" }).readTextFile({ path: "a.txt" }));
console.log(JSON.stringify(said));

export function typed() {
  // @ts-expect-error a needed argument is missing
  files.writeFile({ path: "a" });
  // @ts-expect-error the tool has no such argument
  files.readTextFile({ path: "a", more: 1 });
  // @ts-expect-error of the wrong kind
  todos.addTodo({ text: 1 });
}
"""
CALLS = [(FILES, "write_file", {"path": "a.txt", "content": "α\nβ\n"}), (FILES, "read_text_file", {"path": "a.txt", "head": 1}), (FILES, "read_text_file", {"path": "../out"}),
         (FILES, "read_text_file", {"path": "a.txt", "head": 1, "tail": 1}), (TODOS, "add_todo", {"text": "milk"}), (TODOS, "add_todo", {"text": "eggs"}), (TODOS, "list_todos", {})]


def world(tmp, side):
    """A fresh workspace at the same path for each side, and a home of its own."""
    work = Path(tmp) / "work"
    shutil.rmtree(work, ignore_errors=True)
    work.mkdir()
    return Home(Path(tmp) / side), work


def trace(home, work):
    return [{k: v for k, v in l.items() if k not in ("at", "trace", "ms")} for f in sorted((home.home / "traces").glob("*.jsonl")) for l in map(json.loads, f.read_text().splitlines())]


def as_client(tmp, runtime):
    home, work = world(tmp, runtime[0])
    for name in "files", "todos", "use": shutil.copy(Path(tmp) / f"{name}.ts", work)
    got = run([*runtime, "use.ts"], env=dict(home.env, FILES=FILES, TODOS=TODOS), cwd=work, capture_output=True, text=True, timeout=60)
    assert got.returncode == 0, got
    said = [tuple(s) for s in json.loads(got.stdout)]
    nowhere = said.pop()
    assert nowhere[0] == "unreachable" and "nowhere" in nowhere[1], nowhere
    for name in "files", "todos", "use": (work / f"{name}.ts").unlink()
    return said, trace(home, work)


def as_agent(tmp):
    """Through `mcp`, as Claude Code and Codex call, and through `call`, as OpenCode and Pi do."""
    home, work = world(tmp, "mcp")
    agents = {p: Client(home, p, work).begin() for p in (FILES, TODOS)}
    said = [agents[p].tool(tool, **args) for p, tool, args in CALLS]
    for a in agents.values(): a.close()
    mcp = said, trace(home, work)
    home, work = world(tmp, "call")
    said = []
    for p, tool, args in CALLS:
        got = json.loads(run([p, "call"], input=json.dumps({"tool": tool, "args": json.dumps(args, ensure_ascii=False, separators=(",", ":"))}), env=home.env, cwd=work, capture_output=True, text=True).stdout)
        said.append((None, got["Text"]["0"]) if "Text" in got else (got["Refused"]["0"]["code"], got["Refused"]["0"]["message"]))
    return mcp, (said, trace(home, work))


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        for name, program in ("files", FILES), ("todos", TODOS):
            (Path(tmp) / f"{name}.ts").write_text(run([program, "client"], capture_output=True, text=True, check=True).stdout)
        (Path(tmp) / "use.ts").write_text(USE)
        if shutil.which("deno"):
            got = run(["deno", "check", "use.ts"], cwd=tmp, capture_output=True, text=True)
            assert got.returncode == 0, got.stderr
            print("ok the client type-checks, and wrong arguments do not")
        mcp, call = as_agent(tmp)
        codes = [code for code, _ in mcp[0]]
        assert codes == [None, None, "fs_denied", "invalid_args", None, None, None] and mcp[0][-1][1] == "1. - [ ] milk\n2. - [ ] eggs", mcp[0]
        assert call == mcp, "the agents' two ways agree"
        runtimes = [["node"]] + [r for r in (["bun"], ["deno", "run", "-A"]) if shutil.which(r[0])]
        for runtime in runtimes:
            said, lines = as_client(tmp, runtime)
            assert said == mcp[0], (runtime, said, mcp[0])
            assert lines == mcp[1], (runtime, lines, mcp[1])
        print(f"ok {len(CALLS)} calls through the client in {', '.join(r[0] for r in runtimes)}: the same answers, refusals and trace as an agent's")
