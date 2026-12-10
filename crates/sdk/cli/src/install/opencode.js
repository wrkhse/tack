// Relays the session events tack's hooks read, until `signal` aborts.
async function listen(ctx, signal) {
  try {
    for await (const event of ctx.event.subscribe({ signal })) {
      const data = event.data ?? {};
      if (event.type === "session.text.ended" && data.text)
        ask("Message", { role: "assistant", text: data.text }, false);
      if (event.type === "session.execution.succeeded") ask("Idle", {}, false);
      if (event.type === "permission.asked") askPermission(ctx, data);
    }
  } catch {
    // The stream ends with the session.
  }
}

// A deny answers the question for the user; an allow leaves it to them.
async function askPermission(ctx, data) {
  const payload = {
    tool: data.action,
    input: { resources: data.resources, metadata: data.metadata },
  };
  const verdict = await ask("Ask", payload, false);
  if (verdict.verdict !== "deny") return;
  await ctx.permission.reply({
    sessionID: data.sessionID,
    requestID: data.id,
    decision: { decision: "reject", message: verdict.reason },
  });
}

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
    if (answers("Prompt") || answers("Message")) {
      await ctx.session.hook("prompt", async (event) => {
        const text = event.prompt.text;
        if (answers("Message")) ask("Message", { role: "user", text }, false);
        const verdict = await ask("Prompt", { text }, false);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite")
          event.prompt.text = verdict.payload.text;
      });
    }
    const events = new AbortController();
    if (answers("Message") || answers("Idle") || answers("Ask"))
      listen(ctx, events.signal);
    return async () => {
      events.abort();
      await settled();
      mcp.close();
    };
  },
};
