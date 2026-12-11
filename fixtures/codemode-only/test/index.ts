// The original tests' "./index", over the plugin `codemode-only install
// opencode` wrote: `default` is that plugin, and moveDirectToolsToCodeMode is
// the transform it registers for ToolList. CODEMODE_ONLY_PLUGIN is its path.

const path = process.env.CODEMODE_ONLY_PLUGIN;
if (!path) throw new Error("CODEMODE_ONLY_PLUGIN names the installed plugin");
const plugin = (await import(path)).default;

// Its last transform is ToolList's; the first lists the plugin's own tools.
const transforms: ((editor: unknown) => void)[] = [];
await plugin.setup({
  tool: {
    transform: async (fn: (editor: unknown) => void) => {
      transforms.push(fn);
    },
  },
});

export function moveDirectToolsToCodeMode(editor: unknown): void {
  transforms[transforms.length - 1](editor);
}

export default plugin;
