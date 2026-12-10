# note-check

The hook proof plugin: `note_check` answers `ToolBefore` in every harness
and refuses any call whose input names a file in `protected/`.

```bash
tack build fixtures/note-check --target mcp --out dist
dist/note-check install opencode   # or claude, codex, pi
```

```text
write protected/a.md in Pi  → note-check: protected/ is read-only (write)
apply_patch ok.md in Codex  → allowed
```

Each run is a line of `~/.local/state/note-check/hooks.log`.
`tests/hook.rs` runs the built binary with each harness's hook input.
