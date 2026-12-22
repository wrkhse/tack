# codemode-only

Moves every OpenCode tool into Code Mode but `question` and `todowrite`,
by rewriting `ToolList`. OpenCode asks again on every registry reload.

```bash
tack build fixtures/codemode-only --target mcp --out dist
dist/codemode-only install opencode
```

`test/` holds the original plugin's tests, unchanged; `test/index.ts` is
their `./index` over the installed plugin:

```bash
CODEMODE_ONLY_PLUGIN=~/.config/opencode/plugins/codemode-only/index.js \
  bun test fixtures/codemode-only/test
```
