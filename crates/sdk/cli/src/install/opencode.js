const RELAYED = [
  "session.text.ended",
  "session.execution.succeeded",
  "permission.asked",
];

// Whether the session is in this plugin's project: OpenCode loads the plugin
// once per open project, and each hears every session's events.
async function isOurs(ctx, sessionID) {
  try {
    const session = await ctx.session.get({ sessionID });
    return session.location.directory === ctx.location.directory;
  } catch {
    return false;
  }
}

// Relays the session events tack's hooks read, until `signal` aborts.
async function listen(ctx, ask, signal) {
  try {
    for await (const event of ctx.event.subscribe({ signal })) {
      if (!RELAYED.includes(event.type)) continue;
      const data = event.data ?? {};
      if (!(await isOurs(ctx, data.sessionID))) continue;
      if (event.type === "session.text.ended" && data.text)
        ask("Message", { role: "assistant", text: data.text }, false);
      if (event.type === "session.execution.succeeded")
        idle(ctx, ask, data.sessionID).catch(() => {});
      if (event.type === "permission.asked") askPermission(ctx, ask, data);
    }
  } catch {
    // The stream ends with the session.
  }
}

// The sessions a nudge continued since their user's last message.
const nudged = new Set();

// A nudge gives the agent one more turn. A subagent's session is left to rest:
// its own agent is waiting for the answer.
async function idle(ctx, ask, sessionID) {
  const payload = { nudged: nudged.has(sessionID) };
  const verdict = await ask("Idle", payload, false);
  if (verdict.verdict !== "annotate") return;
  const session = await ctx.session.get({ sessionID });
  if (session.parentID) return;
  nudged.add(sessionID);
  const text = verdict.fields.text;
  await ctx.session.synthetic({ sessionID, text, description: PLUGIN });
}

// A deny answers the question for the user; an allow leaves it to them.
async function askPermission(ctx, ask, data) {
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

// How long OpenCode's synchronous transforms wait for ToolList and Models.
const TRANSFORM_DEADLINE_MS = 10_000;

// A transform hook that gave no verdict in time; the list stays as built.
class HookTimeout extends Error {
  constructor(name) {
    super(
      `${PLUGIN}: hook ${name} gave no verdict within ${TRANSFORM_DEADLINE_MS / 1000}s`,
    );
    this.name = "HookTimeout";
  }
}

// Runs hook `name` before returning: OpenCode's transforms are synchronous
// and replay on every registry reload, so each replay asks again. A hook
// that fails keeps the list; one past the deadline throws HookTimeout.
function askNow(cwd, name, payload) {
  const run = spawnSync(BIN, ["--tack-hook", HARNESS], {
    cwd,
    input: JSON.stringify({ hook: name, payload }),
    encoding: "utf8",
    timeout: TRANSFORM_DEADLINE_MS,
    maxBuffer: MAX_VERDICT,
    stdio: ["pipe", "pipe", "ignore"],
  });
  if (run.error?.code === "ETIMEDOUT") throw new HookTimeout(name);
  try {
    return JSON.parse(run.stdout);
  } catch {
    return { verdict: "allow" };
  }
}

const TOOL_OPTIONS = ["namespace", "codemode", "pinned"];

function toolList(editor) {
  return editor.list().map((tool) => ({
    id: tool.id,
    namespace: tool.options?.namespace,
    codemode: tool.options?.codemode,
    pinned: tool.options?.pinned,
  }));
}

// A rewrite is the list the agent gets: a tool left out is removed, and an
// option it changes is set, or removed when the rewrite leaves it out.
function applyToolList(editor, verdict) {
  if (verdict.verdict !== "rewrite") return;
  const wanted = new Map(verdict.payload.tools.map((tool) => [tool.id, tool]));
  for (const tool of editor.list()) {
    const want = wanted.get(tool.id);
    if (!want) {
      editor.remove(tool.id);
      continue;
    }
    const same = (key) =>
      JSON.stringify(tool.options?.[key]) === JSON.stringify(want[key]);
    const changed = TOOL_OPTIONS.filter((key) => !same(key));
    if (changed.length === 0) continue;
    editor.update(tool.id, (draft) => {
      const options = { ...draft.options };
      for (const key of changed) {
        if (want[key] === undefined) delete options[key];
        else options[key] = want[key];
      }
      draft.options = options;
    });
  }
}

function models(editor) {
  return editor.list().map((model) => {
    const provider = String(model.providerID);
    const id = String(model.id);
    const source = editor.provider.get(provider)?.models.get(id)?.limit;
    return { provider, id, limit: model.limit, source };
  });
}

// A rewrite is the catalog: a model left out is removed, and a changed limit
// is set.
function applyModels(editor, verdict) {
  if (verdict.verdict !== "rewrite") return;
  const key = (model) => `${model.provider}/${model.id}`;
  const wanted = new Map(
    verdict.payload.models.map((model) => [key(model), model]),
  );
  for (const model of models(editor)) {
    const want = wanted.get(key(model));
    if (!want) {
      editor.remove(model.provider, model.id);
      continue;
    }
    if (JSON.stringify(want.limit) === JSON.stringify(model.limit)) continue;
    editor.update(model.provider, model.id, (draft) => {
      draft.limit = { ...want.limit };
    });
  }
}

export default {
  id: PLUGIN,
  async setup(ctx) {
    const cwd = ctx.location?.directory;
    const ask = asker(cwd);
    const mcp = client(cwd);
    const tools = await mcp.tools();
    await ctx.tool.transform((editor) => {
      editor.namespace({ name: PLUGIN, description: DESCRIPTION });
      for (const tool of tools) {
        editor.add({
          name: tool.name,
          description: tool.description,
          input: tool.inputSchema,
          options: { namespace: PLUGIN },
          execute: async (input, context) => {
            const call = { session: context.sessionID, id: context.id };
            return {
              content: await mcp.call(tool.name, input, call, context.signal),
            };
          },
        });
      }
    });
    if (answers("ToolList"))
      await ctx.tool.transform((editor) =>
        applyToolList(
          editor,
          askNow(cwd, "ToolList", { tools: toolList(editor) }),
        ),
      );
    if (answers("Models"))
      await ctx.model.transform((editor) =>
        applyModels(editor, askNow(cwd, "Models", { models: models(editor) })),
      );
    // A thrown error refuses the call, or fails it once it ran; the agent
    // reads its message.
    if (answers("ToolBefore")) {
      await ctx.tool.hook("execute.before", async (event) => {
        const payload = { tool: event.tool, input: event.input };
        const call = { session: event.sessionID, id: event.id };
        const verdict = await ask("ToolBefore", payload, true, call);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite") event.input = verdict.payload.input;
      });
    }
    if (answers("ToolAfter")) {
      await ctx.tool.hook("execute.after", async (event) => {
        const done = event.status === "completed";
        const result = done ? event.result : { error: event.error };
        const payload = { tool: event.tool, input: event.input, result };
        const call = { session: event.sessionID, id: event.id };
        const verdict = await ask("ToolAfter", payload, true, call);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
        if (verdict.verdict === "rewrite" && done)
          event.result = verdict.payload.result;
      });
    }
    if (answers("Prompt") || answers("Message") || answers("Idle")) {
      await ctx.session.hook("prompt", async (event) => {
        nudged.delete(event.sessionID);
        const text = event.prompt.text;
        if (answers("Message")) ask("Message", { role: "user", text }, false);
        const verdict = await ask("Prompt", { text }, false);
        if (verdict.verdict === "deny") throw new Error(verdict.reason);
      });
    }
    const events = new AbortController();
    if (answers("Message") || answers("Idle") || answers("Ask"))
      listen(ctx, ask, events.signal);
    return async () => {
      events.abort();
      await settled();
      mcp.close();
    };
  },
};
