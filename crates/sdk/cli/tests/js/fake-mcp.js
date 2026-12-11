#!/usr/bin/env node
// A stand-in `<plugin> --mcp` for the generated client's tests. FAKE_MODE
// picks how it answers tools/call: ok, silent, exit or flood.
const readline = require("node:readline");

const mode = process.env.FAKE_MODE;

// `--tack-hook`: FAKE_HOOK slow never answers; rewrite drops the tool
// `drop` and the model `gone`, moves each tool into Code Mode and gives each
// model its source limits.
if (process.argv.includes("--tack-hook")) {
  if (process.env.FAKE_HOOK === "slow") setInterval(() => {}, 1000);
  else {
    let input = "";
    process.stdin.on("data", (chunk) => (input += chunk));
    process.stdin.on("end", () => {
      const { hook, payload } = JSON.parse(input);
      const rewritten =
        hook === "ToolList"
          ? {
              tools: payload.tools
                .filter((tool) => tool.id !== "drop")
                .map((tool) => ({
                  ...tool,
                  codemode: true,
                  pinned: undefined,
                })),
            }
          : {
              models: payload.models
                .filter((model) => model.id !== "gone")
                .map((model) => ({ ...model, limit: model.source })),
            };
      process.stdout.write(
        JSON.stringify({ verdict: "rewrite", hook, payload: rewritten }),
      );
    });
  }
  return;
}
const reply = (id, result) =>
  process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, result })}\n`);

readline.createInterface({ input: process.stdin }).on("line", (line) => {
  const message = JSON.parse(line);
  if (message.method === "initialize") return reply(message.id, {});
  if (message.method === "tools/list")
    return reply(message.id, { tools: [{ name: "echo" }] });
  if (message.method !== "tools/call") return;
  if (mode === "silent") return;
  if (mode === "flood") return process.stdout.write("x".repeat(4096));
  if (mode === "exit") {
    process.stderr.write("bye");
    process.exit(3);
  }
  const say = message.params.arguments.say;
  reply(message.id, {
    content: [{ type: "text", text: JSON.stringify(say) }],
    isError: say === "fail",
  });
});
