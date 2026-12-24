// Drives the generated OpenCode plugin's ToolList and Models transforms
// against stand-in editors and prints what they came to, as JSON.
import plugin from "./plugin.mjs";

const registered = { tool: [], model: [] };
const cleanup = await plugin.setup({
  location: { directory: process.cwd() },
  tool: { transform: async (fn) => registered.tool.push(fn) },
  model: { transform: async (fn) => registered.model.push(fn) },
});

const tools = [
  { id: "keep", options: { codemode: false, permission: "p", pinned: true } },
  { id: "drop", options: {} },
];
const models = [
  {
    providerID: "openai",
    id: "m",
    limit: { context: 400, input: 272, output: 10 },
  },
  { providerID: "openai", id: "gone", limit: { context: 1, output: 1 } },
];
const source = { context: 1000, input: 900, output: 10 };
const toolEditor = {
  list: () => tools,
  update: (id, edit) => edit(tools.find((tool) => tool.id === id)),
  remove: (id) =>
    tools.splice(
      tools.findIndex((tool) => tool.id === id),
      1,
    ),
};
const modelEditor = {
  list: () => models,
  update: (_, id, edit) => edit(models.find((model) => model.id === id)),
  remove: (_, id) =>
    models.splice(
      models.findIndex((model) => model.id === id),
      1,
    ),
  provider: { get: () => ({ models: new Map([["m", { limit: source }]]) }) },
};

let error = null;
try {
  registered.tool.at(-1)(toolEditor);
  registered.model.at(-1)(modelEditor);
} catch (thrown) {
  error = { name: thrown.name, message: thrown.message };
}
await cleanup();
console.log(JSON.stringify({ tools, models, error }));
