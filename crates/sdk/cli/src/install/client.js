import { spawn } from "node:child_process";

// The plugin's worker gives up after 60 s; a request waits a little longer.
const DEADLINE_MS = 75_000;
// The largest reply line read before the server is stopped.
const MAX_LINE = 32 * 1024 * 1024;
// One start, then one restart after the server exits.
const MAX_STARTS = 2;

// A tool's text arrives as a JSON string, as incur serves a command's output.
function unquote(text) {
  try {
    const value = JSON.parse(text);
    return typeof value === "string" ? value : text;
  } catch {
    return text;
  }
}

// One `<plugin> --mcp` process per session, started on the first call and
// stopped when the session ends.
function client() {
  let server = null;
  let starts = 0;
  let next = 1;

  function start() {
    starts += 1;
    const proc = spawn(BIN, ["--mcp"], { stdio: ["pipe", "pipe", "pipe"] });
    const pending = new Map();
    const state = { proc, pending, ready: null, stderr: "" };
    let buffer = "";

    const fail = (error) => {
      for (const waiter of pending.values()) waiter.reject(error);
      pending.clear();
    };
    proc.stdin.on("error", () => {});
    proc.stderr.setEncoding("utf8");
    proc.stderr.on("data", (chunk) => {
      state.stderr = (state.stderr + chunk).slice(-2048);
    });
    proc.stdout.setEncoding("utf8");
    proc.stdout.on("data", (chunk) => {
      buffer += chunk;
      if (buffer.length > MAX_LINE) {
        proc.kill();
        return;
      }
      for (
        let end = buffer.indexOf("\n");
        end >= 0;
        end = buffer.indexOf("\n")
      ) {
        const line = buffer.slice(0, end);
        buffer = buffer.slice(end + 1);
        settle(pending, line);
      }
    });
    proc.on("error", (error) => {
      if (server === state) server = null;
      fail(new Error(`${PLUGIN} --mcp could not start: ${error.message}`));
    });
    proc.on("exit", (code, signal) => {
      if (server === state) server = null;
      const why = state.stderr.trim();
      fail(
        new Error(
          `${PLUGIN} --mcp exited (${signal ?? code})${why ? `: ${why}` : ""}`,
        ),
      );
    });

    server = state;
    state.ready = send(state, "initialize", {
      protocolVersion: "2025-06-18",
      capabilities: {},
      clientInfo: { name: `tack-${PLUGIN}`, version: "1" },
    }).then(() =>
      write(state, { jsonrpc: "2.0", method: "notifications/initialized" }),
    );
    return state;
  }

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

  function write(state, message) {
    state.proc.stdin.write(`${JSON.stringify(message)}\n`);
  }

  function send(state, method, params, signal) {
    return new Promise((resolve, reject) => {
      const id = next++;
      const done = (settle) => (value) => {
        clearTimeout(timer);
        signal?.removeEventListener("abort", abort);
        settle(value);
      };
      const abort = () => {
        state.pending.delete(id);
        done(reject)(new Error(`${method} was cancelled`));
      };
      const timer = setTimeout(() => {
        state.pending.delete(id);
        done(reject)(
          new Error(`${method} got no reply within ${DEADLINE_MS / 1000}s`),
        );
      }, DEADLINE_MS);
      if (signal?.aborted) return abort();
      signal?.addEventListener("abort", abort, { once: true });
      state.pending.set(id, { resolve: done(resolve), reject: done(reject) });
      write(state, { jsonrpc: "2.0", id, method, params });
    });
  }

  function running() {
    if (server) return server;
    if (starts >= MAX_STARTS) {
      throw new Error(
        `${PLUGIN} --mcp exited ${starts} times; start a new session`,
      );
    }
    return start();
  }

  return {
    async call(name, args, signal) {
      const state = running();
      await state.ready;
      const result = await send(
        state,
        "tools/call",
        { name, arguments: args ?? {} },
        signal,
      );
      const text = (result.content ?? [])
        .filter((part) => part.type === "text")
        .map((part) => part.text)
        .join("\n");
      if (result.isError) throw new Error(text);
      return unquote(text);
    },
    // Stops the server; a later call starts a fresh one.
    close() {
      const state = server;
      server = null;
      starts = 0;
      state?.proc.kill();
    },
  };
}
