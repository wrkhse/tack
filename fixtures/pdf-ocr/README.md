# pdf-ocr

Adds a PDF's text, read by `indra-ocr`, to what a harness's `read`
returns for it: `ToolAfter`, `.only([Read])`, taking `ReadFiles`,
`WriteFiles` and `Exec`, and a 5-minute limit, as the original's OCR timeout.
The text is cached in `$XDG_CACHE_HOME/pdf-ocr`.
`pdf-ocr logs` lists each read, and under it how long `indra-ocr` ran and
whether it failed, as `ocr`.
Until the user grants all three, the hook does not run, and its log says so.

```bash
tack build fixtures/pdf-ocr --target mcp --out dist
dist/pdf-ocr grant --read ~/Documents --write ~/.cache/pdf-ocr \
  --exec "$(command -v indra-ocr)"
dist/pdf-ocr install opencode
```

`src/lib.rs` holds the original's tests, by name and data, with an OCR
runner in place of `runOcr`; `tests/ocr.rs` runs the same reads through the
built plugin in its sandbox with a stand-in `indra-ocr`.
