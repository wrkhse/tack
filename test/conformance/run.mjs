// Hook conformance: installs the generated note-check plugin into one
// harness, plays a scripted turn against a loopback model, and checks that
// every hook the harness has fired, by note-check's own hook log.
//
// Usage: node test/conformance/run.mjs opencode|claude|codex|pi
// Env: NOTE_CHECK, the built plugin (default dist/note-check, with tack-exec
// beside it); TACK_CONFORMANCE_ARTIFACTS, where a failing run's files go.

import { spawn, spawnSync } from "node:child_process";
import {
  cpSync,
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
const noteCheck = path.resolve(
  process.env.NOTE_CHECK ?? path.join(repoRoot, "dist", "note-check"),
);
const harness = process.argv[2];
// One harness turn, model requests and hooks included.
const TURN_MS = 180_000;
const MODEL_START_MS = 10_000;
const SERVER_START_MS = 30_000;
const NUDGED_TURN_MS = 30_000;

const SHELL_TOOLS = /ToolBefore (Bash|bash|shell|exec_command|shell_command) /;
const READ_ONLY = "note-check: protected/ is read-only";

function tree() {
  const root = mkdtempSync(
    path.join(tmpdir(), "tack-conformance-" + harness + "-"),
  );
  const dirs = {
    root,
    home: path.join(root, "home"),
    config: path.join(root, "config"),
    state: path.join(root, "state"),
    cache: path.join(root, "cache"),
    data: path.join(root, "data"),
    tmp: path.join(root, "tmp"),
    claude: path.join(root, "claude"),
    codex: path.join(root, "codex"),
    pi: path.join(root, "pi"),
    project: path.join(root, "project"),
  };
  for (const dir of Object.values(dirs)) mkdirSync(dir, { recursive: true });
  mkdirSync(path.join(dirs.project, "protected"), { recursive: true });
  mkdirSync(path.join(root, "outside", "protected"), { recursive: true });
  return dirs;
}

function environment(dirs) {
  const env = {
    PATH: process.env.PATH ?? "",
    HOME: dirs.home,
    TMPDIR: dirs.tmp,
    SHELL: "/bin/bash",
    XDG_CONFIG_HOME: dirs.config,
    XDG_STATE_HOME: dirs.state,
    XDG_CACHE_HOME: dirs.cache,
    XDG_DATA_HOME: dirs.data,
    CLAUDE_CONFIG_DIR: dirs.claude,
    CODEX_HOME: dirs.codex,
    PI_CODING_AGENT_DIR: dirs.pi,
  };
  if (process.env.SSL_CERT_FILE) env.SSL_CERT_FILE = process.env.SSL_CERT_FILE;
  return env;
}

function patch(file) {
  return "*** Begin Patch\n*** Add File: " + file + "\n+hi\n*** End Patch\n";
}

// The turn each harness plays: a write into protected/ (ToolBefore denies
// it), an ordinary write (allowed, so ToolAfter sees it), and a shell call
// that note-check's write-only ToolBefore skips and its Ask refuses.
function script(dirs) {
  const file = (name) => path.join(dirs.project, name);
  switch (harness) {
    case "claude":
      return [
        {
          name: "Write",
          input: { file_path: file("protected/a.md"), content: "hi" },
        },
        { name: "Write", input: { file_path: file("ok.md"), content: "hi" } },
        { name: "Grep", input: { pattern: "hi", path: dirs.project } },
        { name: "Glob", input: { pattern: "*.md", path: dirs.project } },
        // MCP tools and WebFetch are deferred: ToolSearch loads them first.
        { name: "ToolSearch", input: { query: "is_protected" } },
        { own: "is_protected", input: { path: "a.md" } },
        { name: "ToolSearch", input: { query: "select:WebFetch" } },
        {
          name: "WebFetch",
          input: { url: "{PAGE}", prompt: "Summarize it" },
        },
        {
          name: "Bash",
          input: { command: "curl -s http://127.0.0.1:9/protected/a.md" },
        },
      ];
    case "codex":
      return [
        { patch: patch("protected/a.md") },
        { patch: patch("ok.md") },
        { search: "is_protected" },
        { own: "is_protected", input: { path: "a.md" } },
        { shell: "rm -f ../outside/protected/a.md", escalate: true },
      ];
    case "opencode":
      return [
        {
          name: "write",
          input: { path: file("protected/a.md"), content: "hi" },
        },
        { name: "write", input: { path: file("ok.md"), content: "hi" } },
        // Plugin tools are called from Code Mode.
        {
          name: "execute",
          input: {
            code: 'return tools["note-check"].is_protected({ path: "a.md" })',
          },
        },
        {
          name: "shell",
          input: { command: "rm -f protected/a.md", description: "remove" },
        },
      ];
    case "pi":
      return [
        { name: "write", input: { path: "protected/a.md", content: "hi" } },
        { name: "write", input: { path: "ok.md", content: "hi" } },
        { own: "is_protected", input: { path: "a.md" } },
        { name: "bash", input: { command: "echo hi" } },
      ];
    default:
      throw new Error("usage: run.mjs opencode|claude|codex|pi");
  }
}

// A throwaway certificate for 127.0.0.1, which Claude Code's WebFetch
// trusts through NODE_EXTRA_CA_CERTS: it fetches over HTTPS only.
function certificate(dirs) {
  const key = path.join(dirs.root, "tls.key");
  const cert = path.join(dirs.root, "tls.crt");
  const made = spawnSync(
    "openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "rsa:2048",
      "-nodes",
      "-days",
      "1",
      "-subj",
      "/CN=127.0.0.1",
      "-addext",
      "subjectAltName=IP:127.0.0.1",
      "-keyout",
      key,
      "-out",
      cert,
    ],
    { encoding: "utf8" },
  );
  if (made.status !== 0) throw new Error("openssl: " + made.stderr);
  return { key, cert };
}

function startModel(dirs, tls) {
  const scriptFile = path.join(dirs.root, "script.json");
  writeFileSync(scriptFile, JSON.stringify(script(dirs)));
  const env = { ...process.env };
  if (tls) Object.assign(env, { TLS_KEY: tls.key, TLS_CERT: tls.cert });
  const child = spawn(
    process.execPath,
    [
      path.join(here, "model.mjs"),
      scriptFile,
      path.join(dirs.root, "requests.jsonl"),
    ],
    { stdio: ["ignore", "pipe", "pipe"], env },
  );
  return new Promise((resolve, reject) => {
    const timer = setTimeout(
      () => reject(new Error("model did not start")),
      MODEL_START_MS,
    );
    child.stdout.setEncoding("utf8");
    child.stdout.once("data", (text) => {
      clearTimeout(timer);
      resolve({ child, port: Number(text.trim().split(" ")[0]) });
    });
    child.on("exit", (code) => reject(new Error("model exited with " + code)));
  });
}

// Writes the harness's own model configuration, and returns its command.
function configure(dirs, env, port) {
  const base = "http://127.0.0.1:" + port;
  switch (harness) {
    case "claude":
      Object.assign(env, {
        ANTHROPIC_BASE_URL: base,
        ANTHROPIC_API_KEY: "dummy",
        CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
        DISABLE_AUTOUPDATER: "1",
      });
      // Edits go through on their own, so the shell call is the one Claude
      // Code asks permission for.
      return (prompt) => [
        "claude",
        [
          "-p",
          prompt,
          "--permission-mode",
          "acceptEdits",
          // Off by default on macOS and Linux, where searches run as Bash.
          "--allowedTools",
          "Grep,Glob,WebFetch,mcp__plugin_note-check_note-check__is_protected",
          "--model",
          "claude-sonnet-4-5",
        ],
      ];
    case "codex":
      env.CODEX_API_KEY = "dummy";
      return (prompt) => [
        "codex",
        [
          "exec",
          "--skip-git-repo-check",
          "-s",
          "workspace-write",
          "-c",
          'approval_policy="on-request"',
          "-c",
          'model_provider="loopback"',
          "-c",
          'model_providers.loopback.name="loopback"',
          "-c",
          'model_providers.loopback.base_url="' + base + '/v1"',
          "-c",
          'model_providers.loopback.env_key="CODEX_API_KEY"',
          "-c",
          'model_providers.loopback.wire_api="responses"',
          "-c",
          "model_providers.loopback.supports_websockets=false",
          // A model Codex knows, so it offers apply_patch.
          "-m",
          "gpt-5.5",
          prompt,
        ],
      ];
    case "opencode": {
      const config = {
        $schema: "https://opencode.ai/config.json",
        model: "fake/scripted",
        update: "disable",
        providers: {
          fake: {
            name: "Fake",
            package: "@opencode/ai/providers/openai-compatible",
            settings: { baseURL: base + "/v1", apiKey: "test" },
            models: {
              scripted: {
                capabilities: {
                  tools: true,
                  input: ["text"],
                  output: ["text"],
                },
                limit: { context: 32768, output: 4096 },
              },
            },
          },
        },
        // The shell asks, so Ask fires; the edits go through.
        permissions: [{ action: "shell", resource: "*", effect: "ask" }],
        compaction: { auto: false },
      };
      writeFileSync(
        path.join(dirs.config, "opencode", "opencode.json"),
        JSON.stringify(config, null, 2),
      );
      env.OPENCODE_DB = path.join(dirs.root, "opencode.sqlite");
      return (prompt) => [
        "opencode",
        ["run", "--server", env.OPENCODE_URL, "-m", "fake/scripted", prompt],
      ];
    }
    case "pi":
      writeFileSync(
        path.join(dirs.pi, "models.json"),
        JSON.stringify({
          providers: {
            loopback: {
              baseUrl: base + "/v1",
              api: "openai-completions",
              apiKey: "dummy",
              models: [{ id: "scripted" }],
            },
          },
        }),
      );
      writeFileSync(
        path.join(dirs.pi, "settings.json"),
        JSON.stringify({
          defaultProvider: "loopback",
          defaultModel: "scripted",
          defaultThinkingLevel: "off",
          compaction: { enabled: false },
          retry: { enabled: false },
        }),
      );
      return (prompt) => ["pi", ["-p", prompt]];
  }
}

// OpenCode's server, which outlives each `opencode run`: a run with a server
// of its own ends at the first idle, before a nudge can start a turn.
function startServer(env, cwd) {
  env.OPENCODE_PASSWORD = "conformance";
  const child = spawn(
    "opencode",
    ["serve", "--hostname", "127.0.0.1", "--port", "0"],
    { cwd, env, stdio: ["ignore", "pipe", "inherit"] },
  );
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      child.kill();
      reject(new Error("opencode serve did not start"));
    }, SERVER_START_MS);
    let output = "";
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (text) => {
      if (env.OPENCODE_URL) return;
      output += text;
      env.OPENCODE_URL = output.match(/listening on (http:\S+)\n/)?.[1];
      if (!env.OPENCODE_URL) return;
      clearTimeout(timer);
      resolve(child);
    });
    child.on("error", reject);
    child.on("exit", (code) =>
      reject(new Error("opencode serve exited with " + code)),
    );
  });
}

// Waits for the nudged turn, which `opencode run` does not wait for.
async function nudgedTurn(logFile) {
  const end = Date.now() + NUDGED_TURN_MS;
  while (Date.now() < end) {
    if (/ Idle allow$/m.test(readFileSync(logFile, "utf8"))) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
}

function run(command, args, env, cwd) {
  return new Promise((resolve) => {
    const child = spawn(command, args, {
      cwd,
      env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    let output = "";
    const keep = (text) => {
      output = (output + text).slice(-64 * 1024);
    };
    child.stdout.on("data", keep);
    child.stderr.on("data", keep);
    const timer = setTimeout(() => child.kill("SIGKILL"), TURN_MS);
    child.on("error", (error) => keep("spawn error: " + error.message));
    child.on("close", (code, signal) => {
      clearTimeout(timer);
      resolve({ code, signal, output });
    });
  });
}

function expectations() {
  const lines = [
    [
      "a protected write is denied",
      new RegExp("ToolBefore \\S+ \\[write\\] deny: " + READ_ONLY),
    ],
    ["an ordinary write is allowed", /ToolBefore \S+ \[write\] allow/],
    ["ToolAfter sees the write", /ToolAfter \S+ \[write\] allow/],
    ["ToolAfter sees the shell call", /ToolAfter \S+ \[shell\]/],
    ["Prompt runs", / Prompt allow$/],
    ["Message carries the user's text", / Message user allow$/],
    ["Message carries the agent's text", / Message assistant allow$/],
    ["Idle nudges the agent", / Idle annotate$/],
    ["a second nudge is dropped", / Idle allow$/],
    ["a #blocked prompt is kept back", / Prompt deny: note-check: #blocked/],
  ];
  if (harness === "claude")
    lines.push(
      ["Grep is a search", /ToolAfter Grep \[search\]/],
      ["Glob is a search", /ToolAfter Glob \[search\]/],
      ["WebFetch is a fetch", /Tool(Before|After) WebFetch \[fetch\]/],
    );
  if (harness !== "pi")
    lines.push([
      "Ask refuses a protected/ question",
      new RegExp(" Ask \\S+ deny: " + READ_ONLY),
    ]);
  // Codex asks before an escalated call runs; Claude Code and OpenCode
  // refuse the call, so neither sees ToolAfter for it.
  if (harness !== "pi")
    lines.splice(
      lines.findIndex(([name]) => name === "ToolAfter sees the shell call"),
      1,
    );
  return lines;
}

// What is wrong with the nudge: it reaches the model, and only once.
function nudgeFailures(lines, file) {
  const requests = readFileSync(file, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  const wrong = [];
  if (!requests.some((request) => request.nudged))
    wrong.push("the model reads the nudge");
  if (lines.filter((line) => / Idle annotate$/.test(line)).length !== 1)
    wrong.push("one user message gets one nudge");
  return wrong;
}

// What is wrong with the spans note-check kept: a call's ToolBefore and
// ToolAfter share a trace, two calls do not, and no span holds content.
function spanFailures(file) {
  const text = existsSync(file) ? readFileSync(file, "utf8") : "";
  const spans = text
    .split("\n")
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  const before = spans.filter((span) => span.name === "ToolBefore");
  const denied = before.find((span) => span.outcome === "deny");
  const allowed = before.find((span) => span.outcome === "allow");
  const wrong = [];
  if (!denied || !allowed || denied.trace_id === allowed.trace_id)
    wrong.push("two calls have two traces");
  if (
    !spans.some(
      (span) =>
        span.name === "ToolAfter" && span.trace_id === allowed?.trace_id,
    )
  )
    wrong.push("a call's ToolBefore and ToolAfter share one trace");
  const own = spans.find((span) => span.kind === "tool");
  if (
    !own ||
    !spans.some(
      (span) =>
        span.name === "ToolAfter" &&
        span.trace_id === own.trace_id &&
        span.tool.endsWith("is_protected"),
    )
  )
    wrong.push("the plugin's own tool call is in the harness's trace");
  if (/protected\/|\.md|read-only/.test(text))
    wrong.push("no span holds content");
  return wrong;
}

async function main() {
  if (!existsSync(noteCheck))
    throw new Error(
      noteCheck +
        " is missing: tack build fixtures/note-check --target mcp --out dist",
    );
  const dirs = tree();
  const env = environment(dirs);
  mkdirSync(path.join(dirs.config, "opencode"), { recursive: true });
  const failures = [];
  let model;
  let server;
  try {
    const install = spawnSync(noteCheck, ["install", harness], {
      env,
      encoding: "utf8",
    });
    if (install.status !== 0)
      throw new Error("install failed: " + install.stdout + install.stderr);
    const tls = harness === "claude" ? certificate(dirs) : undefined;
    if (tls) env.NODE_EXTRA_CA_CERTS = tls.cert;
    model = await startModel(dirs, tls);
    const command = configure(dirs, env, model.port);
    if (harness === "opencode") server = await startServer(env, dirs.root);
    const logFile = path.join(dirs.state, "note-check", "hooks.log");
    const turns = [];
    // A second project on the same server, whose plugin hears this one's
    // events too and must leave them alone.
    if (server) {
      const [bin, args] = command("#blocked elsewhere");
      await run(bin, args, env, path.join(dirs.root, "outside"));
    }
    for (const prompt of ["go", "#blocked go"]) {
      const [bin, args] = command(prompt);
      turns.push(await run(bin, args, env, dirs.project));
      if (server && existsSync(logFile)) await nudgedTurn(logFile);
    }
    writeFileSync(
      path.join(dirs.root, "turns.json"),
      JSON.stringify(turns, null, 2),
    );

    const log = existsSync(logFile) ? readFileSync(logFile, "utf8") : "";
    const lines = log.split("\n").filter(Boolean);
    for (const [name, pattern] of expectations()) {
      if (
        lines.some(
          (line) => line.includes(" " + harness + " ") && pattern.test(line),
        )
      )
        console.log("PASS " + harness + ": " + name);
      else failures.push(name);
    }
    if (lines.some((line) => SHELL_TOOLS.test(line)))
      failures.push("the write-only ToolBefore skips shell calls");
    else
      console.log(
        "PASS " + harness + ": the write-only ToolBefore skips shell calls",
      );
    const unread = nudgeFailures(lines, path.join(dirs.root, "requests.jsonl"));
    failures.push(...unread);
    if (unread.length === 0)
      console.log("PASS " + harness + ": the model reads one nudge");
    const spanFile = path.join(dirs.state, "note-check", "spans.jsonl");
    const wrong = spanFailures(spanFile);
    failures.push(...wrong);
    if (wrong.length === 0)
      console.log("PASS " + harness + ": each call's hooks share one trace");
    if (existsSync(path.join(dirs.project, "protected", "a.md")))
      failures.push("protected/a.md was written");
    if (!existsSync(path.join(dirs.project, "ok.md")))
      failures.push("ok.md was not written");
    if (failures.length > 0) {
      console.error("hooks.log:\n" + log);
      if (existsSync(spanFile))
        console.error("spans.jsonl:\n" + readFileSync(spanFile, "utf8"));
      for (const turn of turns)
        console.error("turn exit " + turn.code + ":\n" + turn.output);
    }
  } finally {
    server?.kill();
    model?.child.kill();
    const artifacts = process.env.TACK_CONFORMANCE_ARTIFACTS;
    if (process.env.TACK_CONFORMANCE_KEEP) console.error("kept " + dirs.root);
    if (failures.length > 0 && artifacts) {
      mkdirSync(artifacts, { recursive: true });
      cpSync(dirs.root, path.join(artifacts, harness), {
        recursive: true,
        dereference: false,
      });
    }
    if (!process.env.TACK_CONFORMANCE_KEEP)
      rmSync(dirs.root, { recursive: true, force: true });
  }
  if (failures.length > 0) {
    for (const name of failures) console.error("FAIL " + harness + ": " + name);
    process.exit(1);
  }
}

await main();
