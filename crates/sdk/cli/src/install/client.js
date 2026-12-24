import { spawn, spawnSync } from "node:child_process";

// A request other than a tool call waits this long; a call waits its
// tool's TOOL_DEADLINES entry, its limit and a little more.
const DEADLINE_MS = 75_000;
// The largest reply line read before the server is stopped.
const MAX_LINE = 32 * 1024 * 1024;
// One start, then one restart after the server exits.
const MAX_STARTS = 2;
// The most stderr kept to explain an exit.
const MAX_STDERR = 2048;

// incur serves a tool's text as a JSON string.
function unquote(text) {
  try {
    const value = JSON.parse(text);
    return typeof value === "string" ? value : text;
  } catch {
    return text;
  }
}

// Resolves the waiter for a reply line; other lines are ignored.
function settle(pending, line) {
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    return;
  }
  const waiter = pending.get(message.id);
  if (!waiter) return;
  pending.delete(message.id);
  if (message.error)
    waiter.reject(new Error(message.error.message ?? "MCP error"));
  else waiter.resolve(message.result);
}

// Reads reply lines from the server, stopping it past MAX_LINE.
function readReplies(state) {
  let buffer = "";
  state.proc.stdout.setEncoding("utf8");
  state.proc.stdout.on("data", (chunk) => {
    buffer += chunk;
    if (buffer.length > MAX_LINE) {
      state.proc.kill();
      return;
    }
    for (let end = buffer.indexOf("\n"); end >= 0; end = buffer.indexOf("\n")) {
      settle(state.pending, buffer.slice(0, end));
      buffer = buffer.slice(end + 1);
    }
  });
}

// Rejects every waiter when the server fails to start or exits.
function watchExit(session, state) {
  const fail = (error) => {
    if (session.server === state) session.server = null;
    for (const waiter of state.pending.values()) waiter.reject(error);
    state.pending.clear();
  };
  state.proc.on("error", (error) => {
    fail(new Error(`${PLUGIN} --mcp could not start: ${error.message}`));
  });
  state.proc.on("exit", (code, signal) => {
    const why = state.stderr.trim();
    const status = signal ?? code;
    fail(
      new Error(`${PLUGIN} --mcp exited (${status})${why ? `: ${why}` : ""}`),
    );
  });
}

function write(state, message) {
  state.proc.stdin.write(`${JSON.stringify(message)}\n`);
}

// Sends one request; it settles on the reply, the deadline, the signal
// aborting, or the server exiting.
function send(session, state, method, params, signal, deadline = DEADLINE_MS) {
  return new Promise((resolve, reject) => {
    const id = session.next++;
    const done = (finish) => (value) => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
      finish(value);
    };
    const abort = () => {
      state.pending.delete(id);
      done(reject)(new Error(`${method} was cancelled`));
    };
    const timer = setTimeout(() => {
      state.pending.delete(id);
      done(reject)(
        new Error(`${method} got no reply within ${deadline / 1000}s`),
      );
    }, deadline);
    if (signal?.aborted) return abort();
    signal?.addEventListener("abort", abort, { once: true });
    state.pending.set(id, { resolve: done(resolve), reject: done(reject) });
    write(state, { jsonrpc: "2.0", id, method, params });
  });
}

// Starts `<plugin> --mcp` in the session's folder and initializes it.
function start(session) {
  session.starts += 1;
  const proc = spawn(BIN, ["--mcp"], {
    cwd: session.cwd,
    stdio: ["pipe", "pipe", "pipe"],
  });
  const state = { proc, pending: new Map(), ready: null, stderr: "" };
  proc.stdin.on("error", () => {});
  proc.stderr.setEncoding("utf8");
  proc.stderr.on("data", (chunk) => {
    state.stderr = (state.stderr + chunk).slice(-MAX_STDERR);
  });
  readReplies(state);
  watchExit(session, state);
  session.server = state;
  state.ready = send(session, state, "initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: `tack-${PLUGIN}`, version: "1" },
  }).then(() =>
    write(state, { jsonrpc: "2.0", method: "notifications/initialized" }),
  );
  // A server that never initializes is stopped, so the next request restarts it.
  state.ready.catch(() => proc.kill());
  return state;
}

// The running server, started on first use and restarted once after an exit.
async function running(session) {
  if (!session.server) {
    if (session.starts >= MAX_STARTS) {
      throw new Error(
        `${PLUGIN} --mcp exited ${session.starts} times; start a new session`,
      );
    }
    start(session);
  }
  const state = session.server;
  await state.ready;
  return state;
}

// One `<plugin> --mcp` process per session, started on the first request
// and stopped when the session ends.
function client(cwd) {
  const session = { cwd, server: null, starts: 0, next: 1 };
  return {
    // The tools the plugin serves now: those its grants allow.
    async tools() {
      const state = await running(session);
      const result = await send(session, state, "tools/list", {});
      return result.tools ?? [];
    },
    // `call` holds the harness's ids of the tool call.
    async call(name, args, call, signal) {
      const state = await running(session);
      const _meta = { "tack/call": { harness: HARNESS, ...call } };
      const params = { name, arguments: args ?? {}, _meta };
      const deadline = TOOL_DEADLINES[name];
      const result = await send(
        session,
        state,
        "tools/call",
        params,
        signal,
        deadline,
      );
      const text = (result.content ?? [])
        .filter((part) => part.type === "text")
        .map((part) => part.text)
        .join("\n");
      if (result.isError) throw new Error(text);
      return unquote(text);
    },
    close() {
      const state = session.server;
      session.server = null;
      session.starts = 0;
      state?.proc.kill();
    },
  };
}
