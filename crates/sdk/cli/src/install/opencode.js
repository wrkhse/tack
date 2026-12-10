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
    // A thrown error refuses the call, or fails it once it ran; the agent
    // reads its message.
    if (answers("ToolBefore")) {
      await ctx.tool.hook("execute.before", async (event) => {
        const payload = { tool: event.tool, input: event.input };
        const verdict = await ask("ToolBefore", payload, true);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite") event.input = verdict.payload.input;
      });
    }
    if (answers("ToolAfter")) {
      await ctx.tool.hook("execute.after", async (event) => {
        const done = event.status === "completed";
        const result = done ? event.result : { error: event.error };
        const payload = { tool: event.tool, input: event.input, result };
        const verdict = await ask("ToolAfter", payload, true);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite" && done)
          event.result = verdict.payload.result;
      });
    }
    return () => mcp.close();
  },
};
