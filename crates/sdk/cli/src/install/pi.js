// A result for Pi from a rewrite: Pi's own shape, or text.
function piResult(result) {
  if (result && Array.isArray(result.content)) return result;
  const text = typeof result === "string" ? result : JSON.stringify(result);
  return { content: [{ type: "text", text }] };
}

export default async function (pi) {
  const mcp = client();
  for (const tool of await mcp.tools()) {
    pi.registerTool({
      name: `${PLUGIN}_${tool.name}`,
      label: `${PLUGIN} ${tool.name}`,
      description: tool.description,
      parameters: tool.inputSchema,
      async execute(_id, params, signal) {
        const text = await mcp.call(tool.name, params, signal);
        return { content: [{ type: "text", text }], details: {} };
      },
    });
  }
  if (answers("ToolBefore")) {
    pi.on("tool_call", async (event) => {
      const payload = { tool: event.toolName, input: event.input };
      const verdict = await ask("ToolBefore", payload, true);
      if (verdict.verdict === "deny")
        return { block: true, reason: verdict.reason };
      if (verdict.verdict === "rewrite") {
        // Pi runs the call with event.input as mutated in place.
        for (const key of Object.keys(event.input)) delete event.input[key];
        Object.assign(event.input, verdict.payload.input);
      }
    });
  }
  if (answers("ToolAfter")) {
    pi.on("tool_result", async (event) => {
      const result = { content: event.content, isError: event.isError };
      const payload = { tool: event.toolName, input: event.input, result };
      const verdict = await ask("ToolAfter", payload, true);
      if (verdict.verdict === "deny")
        return {
          content: [{ type: "text", text: verdict.reason }],
          isError: true,
        };
      if (verdict.verdict === "rewrite")
        return piResult(verdict.payload.result);
    });
  }
  pi.on("session_shutdown", () => mcp.close());
}
