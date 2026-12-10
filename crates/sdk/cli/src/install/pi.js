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
  if (HOOKS.includes("ToolBefore")) {
    pi.on("tool_call", async (event) => {
      const payload = { tool: event.toolName, input: event.input };
      const verdict = await hook("ToolBefore", payload, true);
      if (verdict.verdict === "deny")
        return { block: true, reason: verdict.reason };
      if (verdict.verdict === "rewrite") {
        // Pi runs the call with event.input as mutated in place.
        for (const key of Object.keys(event.input)) delete event.input[key];
        Object.assign(event.input, verdict.payload.input);
      }
    });
  }
  pi.on("session_shutdown", () => mcp.close());
}
