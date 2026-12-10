# openai-context-limit

Gives each `OpenAI` model the ChatGPT sign-in clamps to 400k context and
272k input its catalog limits back, by rewriting `Models` in OpenCode.

```bash
tack build fixtures/openai-context-limit --target mcp --out dist
dist/openai-context-limit install opencode
```

`test/conformance/transforms.mjs` lists the models in a real OpenCode beside
a stand-in for the clamp and checks the limits it ends with.
