// A result for Pi from a rewrite: Pi's own shape, or text.
function piResult(result) {
  if (result && Array.isArray(result.content)) return result;
  const text = typeof result === "string" ? result : JSON.stringify(result);
  return { content: [{ type: "text", text }] };
}

export default async function (pi) {
  const cwd = process.cwd();
  const ask = asker(cwd);
  const mcp = client(cwd);
  for (const tool of await mcp.tools()) {
    pi.registerTool({
      name: `${PLUGIN}_${tool.name}`,
      label: `${PLUGIN} ${tool.name}`,
      description: tool.description,
      parameters: tool.inputSchema,
      async execute(id, params, signal, _onUpdate, ctx) {
        const call = { session: ctx.sessionManager.getSessionId(), id };
        const text = await mcp.call(tool.name, params, call, signal);
        return { content: [{ type: "text", text }], details: {} };
      },
    });
  }
  if (answers("ToolBefore")) {
    pi.on("tool_call", async (event, ctx) => {
      const payload = { tool: event.toolName, input: event.input };
      const session = ctx.sessionManager.getSessionId();
      const call = { session, id: event.toolCallId };
      const verdict = await ask("ToolBefore", payload, true, call);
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
    pi.on("tool_result", async (event, ctx) => {
      const result = { content: event.content, isError: event.isError };
      const payload = { tool: event.toolName, input: event.input, result };
      const session = ctx.sessionManager.getSessionId();
      const call = { session, id: event.toolCallId };
      const verdict = await ask("ToolAfter", payload, true, call);
      if (verdict.verdict === "deny")
        return {
          content: [{ type: "text", text: verdict.reason }],
          isError: true,
        };
      if (verdict.verdict === "rewrite")
        return piResult(verdict.payload.result);
    });
  }
  if (answers("Prompt") || answers("Message")) {
    pi.on("input", async (event) => {
      const text = event.text;
      if (answers("Message")) ask("Message", { role: "user", text }, false);
      const verdict = await ask("Prompt", { text }, false);
      if (verdict.verdict === "deny") return { action: "handled" };
      return { action: "continue" };
    });
  }
  if (answers("Message")) {
    pi.on("message_end", (event) => {
      const message = event.message;
      if (message?.role !== "assistant") return;
      const text = (message.content ?? [])
        .filter((part) => part.type === "text")
        .map((part) => part.text)
        .join("");
      if (text) ask("Message", { role: "assistant", text }, false);
    });
  }
  if (answers("Idle")) {
    // Whether a nudge continued the session since the user's last message.
    let nudged = false;
    pi.on("input", (event) => {
      if (event.source !== "extension") nudged = false;
    });
    pi.on("agent_settled", async (event) => {
      const verdict = await ask("Idle", { nudged }, false);
      if (verdict.verdict !== "annotate" || event.aborted) return;
      nudged = true;
      const content = verdict.fields.text;
      pi.sendMessage(
        { customType: PLUGIN, content, display: true },
        { triggerTurn: true },
      );
    });
  }
  pi.on("session_shutdown", async () => {
    await settled();
    mcp.close();
  });
}
