# Hook conformance

`run.mjs <harness>` installs the generated note-check plugin
(`tack build fixtures/note-check --target mcp --out dist`) into one harness
in a scratch HOME, plays a scripted turn against `model.mjs`, a loopback
model, and reads note-check's `hooks.log` and `spans.jsonl` back. No request leaves the
machine and no account is used.

The turn writes into `protected/` (`ToolBefore` denies it), writes
`ok.md` (allowed; `ToolAfter` sees it), calls note-check's own tool, whose
span joins the harness's call, and makes a shell call that
note-check's write-only `ToolBefore` skips and its `Ask` refuses. A second
prompt holding `#blocked` is refused by `Prompt`. Each harness must log
every hook it has: `ToolBefore`, `ToolAfter`, `Prompt`, `Message` (user and
assistant), `Idle`, and `Ask` everywhere but Pi.

note-check nudges at every `Idle`. The model must read the nudge, and the
second one must be dropped. OpenCode runs against `opencode serve`: with
`--standalone`, `opencode run` ends at the first idle, before a nudge can
start a turn. A second project is open on that server, and its plugin must
leave the first one's events alone.

| Harness     | Model API        | Job                    | Pinned in                      |
| ----------- | ---------------- | ---------------------- | ------------------------------ |
| OpenCode    | Chat Completions | `e2e` in `check.yml`   | `check.yml`                    |
| Claude Code | Anthropic        | `conformance (claude)` | `claude.yml`                   |
| Codex       | Responses        | `conformance (codex)`  | `test/codex/package-lock.json` |
| Pi          | Chat Completions | `conformance (pi)`     | `test/pi/package-lock.json`    |

```sh
cargo build --workspace --bins
./target/debug/tack build fixtures/note-check --target mcp --out dist
node test/conformance/run.mjs claude
```
