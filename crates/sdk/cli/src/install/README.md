# install

`<plugin> install <harness>` makes the plugin's granted tools and its hooks
native in a coding agent; `<plugin> install <harness> --remove` removes
exactly what it wrote.
Every file names the installed binary by its absolute path, and every call
reaches the same `<plugin> --mcp` front, so it runs in the sandboxed worker.

```mermaid
flowchart LR
    I["filesystem install &lt;harness&gt;"] --> O["OpenCode<br/>~/.config/opencode/plugins/filesystem/index.js"]
    I --> P["Pi<br/>~/.pi/agent/extensions/filesystem/index.js"]
    I --> C["Claude Code<br/>~/.claude/skills/filesystem/.claude-plugin/plugin.json"]
    I --> X["Codex<br/>~/.config/filesystem/codex marketplace<br/>+ codex plugin marketplace add, plugin add"]
    O & P -->|"one --mcp child per session"| M["filesystem --mcp"]
    C & X -->|"bundled MCP server"| M
```

| File          | Role                                                                                                                                            |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| `mod.rs`      | `install` and its `--remove`, `Harness`, where each harness reads, the generated script and manifests                                           |
| `files.rs`    | writes one file; removes it and the folders it leaves empty, up to the harness's plugin folder                                                  |
| `codex.rs`    | the local marketplace, its bundled `hooks/hooks.json`, and `codex plugin …` run with the caller's `CODEX_HOME`, 60 s each                       |
| `trust.rs`    | the trust Codex needs before it runs a bundled hook, written into `$CODEX_HOME/config.toml` and removed by `--remove`                           |
| `hook.js`     | `hook()`: runs `<plugin> --tack-hook <harness>` for one event, 75 s at most; a failure denies a tool hook's call                                |
| `client.js`   | the MCP client both scripts share: `tools()` and `call()`, 75 s per request, one restart after an exit, stopped in cleanup                      |
| `opencode.js` | lists the served tools, registers each with `ctx.tool.transform` under the plugin's namespace, and the plugin's hooks; cleanup stops the client |
| `pi.js`       | lists the served tools, registers `<plugin>_<tool>` with `pi.registerTool`, and the plugin's hooks; `session_shutdown` stops the client         |

```bash
filesystem grant --write ~/work
filesystem install opencode    # or pi, claude, codex
filesystem install opencode --remove
```

- The scripts are generated: `mod.rs` writes the binary path, plugin name
  and description as JSON constants above `client.js` and the harness's
  registration. No JavaScript is built.
- `tests/js` holds a stand-in `--mcp` server and a driver; the unit tests run
  the generated client under node to prove the deadline, the restart and the
  line cap. CI sets `TACK_REQUIRE_NODE`, so a missing node fails there.
- Folders follow each harness: `$XDG_CONFIG_HOME`, `$CLAUDE_CONFIG_DIR`,
  `$PI_CODING_AGENT_DIR`, `$CODEX_HOME` (read by `codex` itself).
- The tools are listed from `<plugin> --mcp` when the harness loads the
  script, so a `grant` shows in the next session without a new `install`.
- Codex starts MCP servers with a reduced environment; the bundled server
  passes on `HOME`, `XDG_CONFIG_HOME` and `XDG_STATE_HOME`, so it reads the
  same grants and keeps its spans in the same log.
- A tool call joins the harness's trace by the ids in its request's `_meta`:
  `tack/call` from the scripts, Claude Code's and Codex's own keys from them.
  `../origin.rs` reads them.
- Hooks: Claude Code's plugin manifest and Codex's bundled `hooks/hooks.json`
  run `<plugin> --tack-hook claude|codex` as a command hook for each event a
  hook of the plugin answers; `OpenCode` and Pi's scripts run
  `<plugin> --tack-hook opencode|pi` from `hook()`. `../hooks` answers.
- Codex runs a bundled hook only once trusted, by the hash of its exact
  definition: `install codex` writes `[hooks.state."<key>"]` and
  `--remove` takes it away, leaving every other line of `config.toml`.
- Codex caches a plugin by version, so `install codex` removes an earlier
  install first. `install codex --remove` still removes the files when Codex no
  longer has the plugin.
