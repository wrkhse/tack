export default function (pi) {
  const mcp = client();
  for (const tool of TOOLS) {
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
  pi.on("session_shutdown", () => mcp.close());
}
