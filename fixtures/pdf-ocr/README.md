# pdf-ocr

Adds a PDF's text, read by `indra-ocr`, to what a harness's `read`
returns for it: `ToolAfter`, `.only([Read])`, needing `FsRead`,
`FsWrite` and `Exec`. The text is cached in `$XDG_CACHE_HOME/pdf-ocr`.
Until the user grants all three, the hook does not run, and its log says so.

```bash
tack build fixtures/pdf-ocr --target mcp --out dist
dist/pdf-ocr grant --read ~/Documents --write ~/.cache/pdf-ocr \
  --exec "$(command -v indra-ocr)"
dist/pdf-ocr install opencode
```

`tests/ocr.rs` runs the built plugin in its sandbox with a stand-in
`indra-ocr`.
