export default {
  id: PLUGIN,
  async setup(ctx) {
    const mcp = client();
    const tools = await mcp.tools();
    await ctx.tool.transform((editor) => {
      editor.namespace({ name: PLUGIN, description: DESCRIPTION });
      for (const tool of tools) {
        editor.add({
          name: tool.name,
          description: tool.description,
          input: tool.inputSchema,
          options: { namespace: PLUGIN },
          execute: async (input, context) => ({
            content: await mcp.call(tool.name, input, context.signal),
          }),
        });
      }
    });
    if (HOOKS.includes("ToolBefore")) {
      // A thrown error refuses the call; the agent reads its message.
      await ctx.tool.hook("execute.before", async (event) => {
        const payload = { tool: event.tool, input: event.input };
        const verdict = await hook("ToolBefore", payload, true);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite") event.input = verdict.payload.input;
      });
    }
    return () => mcp.close();
  },
};
