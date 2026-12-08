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
    return () => mcp.close();
  },
};
