// ToolList and Models in OpenCode: installs the generated codemode-only and
// openai-context-limit plugins into a scratch OpenCode beside a stand-in for
// the ChatGPT sign-in's clamp and a probe, lists the models, and checks what
// the probe saw. Then runs codemode-only's original tests over its plugin.
//
// Usage: node test/conformance/transforms.mjs
// Env: TACK_DIST, the folder tack build wrote both plugins to (default dist).

import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, "../..");
const dist = path.resolve(process.env.TACK_DIST ?? path.join(repoRoot, "dist"));
const STEP_MS = 180_000;
const CHECKED = "gpt-5.5";

const CLAMP = `export default {
  id: "aaa-clamp",
  async setup(ctx) {
    await ctx.model.transform((editor) => {
      for (const model of editor.list("openai"))
        editor.update("openai", String(model.id), (draft) => {
          draft.limit = { ...draft.limit, context: 400000, input: 272000 };
        });
    });
  },
};
`;

const PROBE = `import { appendFileSync } from "node:fs";
const OUT = process.env.PROBE_OUT;
export default {
  id: "zzz-probe",
  async setup(ctx) {
    await ctx.model.transform((editor) => {
      const model = editor.list("openai").find((m) => String(m.id) === "${CHECKED}");
      appendFileSync(OUT, JSON.stringify({ limit: model?.limit }) + "\\n");
    });
    await ctx.tool.transform((editor) => {
      const tools = Object.fromEntries(editor.list().map((t) => [t.id, t.options?.codemode]));
      appendFileSync(OUT, JSON.stringify({ tools }) + "\\n");
    });
  },
};
`;

function run(command, args, options) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    timeout: STEP_MS,
    ...options,
  });
  if (result.error || result.status !== 0)
    throw new Error(
      command +
        " " +
        args.join(" ") +
        ": " +
        (result.error?.message ?? "exit " + result.status) +
        "\n" +
        result.stdout +
        result.stderr,
    );
  return result.stdout;
}

const root = mkdtempSync(path.join(tmpdir(), "tack-transforms-"));
const failures = [];
const check = (name, ok, seen) => {
  if (ok) console.log("PASS opencode: " + name);
  else failures.push(name + ": " + JSON.stringify(seen));
};
try {
  const config = path.join(root, "config");
  const plugins = path.join(config, "opencode", "plugins");
  for (const [name, text] of [
    ["aaa-clamp", CLAMP],
    ["zzz-probe", PROBE],
  ]) {
    mkdirSync(path.join(plugins, name), { recursive: true });
    writeFileSync(path.join(plugins, name, "index.js"), text);
  }
  const probe = path.join(root, "probe.jsonl");
  const env = {
    PATH: process.env.PATH ?? "",
    HOME: path.join(root, "home"),
    TMPDIR: tmpdir(),
    XDG_CONFIG_HOME: config,
    XDG_STATE_HOME: path.join(root, "state"),
    XDG_DATA_HOME: path.join(root, "data"),
    XDG_CACHE_HOME: path.join(root, "cache"),
    OPENCODE_DB: path.join(root, "opencode.sqlite"),
    OPENAI_API_KEY: "dummy",
    PROBE_OUT: probe,
  };
  mkdirSync(env.HOME, { recursive: true });
  for (const plugin of ["codemode-only", "openai-context-limit"]) {
    if (!existsSync(path.join(dist, plugin)))
      throw new Error(
        path.join(dist, plugin) +
          " is missing: tack build fixtures/" +
          plugin +
          " --target mcp --out dist",
      );
    run(path.join(dist, plugin), ["install", "opencode"], { env });
  }

  run("opencode", ["models", "--standalone"], { env, cwd: root });

  const seen = readFileSync(probe, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  const limit = seen.findLast((entry) => entry.limit)?.limit;
  const tools = seen.findLast((entry) => entry.tools)?.tools ?? {};
  check(
    CHECKED + " has its catalog limits back",
    limit?.context > 400000 && limit?.input > 272000,
    limit,
  );
  check("question stays direct", tools.question === false, tools.question);
  check("read moves into Code Mode", tools.read === true, tools.read);
  check("shell moves into Code Mode", tools.shell === true, tools.shell);
  const log = (plugin) => {
    const file = path.join(env.XDG_STATE_HOME, plugin, "hooks.log");
    return existsSync(file) ? readFileSync(file, "utf8") : "";
  };
  check(
    "ToolList is answered with a rewrite",
    / opencode ToolList rewrite$/m.test(log("codemode-only")),
    log("codemode-only"),
  );
  check(
    "Models is answered with a rewrite",
    / opencode Models rewrite$/m.test(log("openai-context-limit")),
    log("openai-context-limit"),
  );

  const tests = run("bun", ["test"], {
    cwd: path.join(repoRoot, "fixtures", "codemode-only", "test"),
    env: {
      ...env,
      CODEMODE_ONLY_PLUGIN: path.join(plugins, "codemode-only", "index.js"),
    },
  });
  console.log(tests.trim());
} catch (error) {
  failures.push(error.message);
} finally {
  rmSync(root, { recursive: true, force: true });
}
if (failures.length > 0) {
  for (const failure of failures) console.error("FAIL opencode: " + failure);
  process.exit(1);
}
