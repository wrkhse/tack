// A loopback model for the hook conformance runs. It speaks Anthropic
// Messages (Claude Code), the Responses API (Codex) and Chat Completions
// (OpenCode, Pi), plays one scripted turn, and prints its port. No request
// leaves this machine.
//
// argv: <script.json> [request log]
// The script is a list of tool calls, each { name, input }; for Codex also
// { patch } and { shell, escalate } (see codexCall). A request carrying n
// tool results gets call n + 1, then the text "done". A step { own, input }
// calls the plugin's own tool `own`, by the name the harness offers it under.

import { appendFileSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createSecureServer } from "node:https";
import zlib from "node:zlib";

const MAX_REQUESTS = 60;
const MAX_BODY_BYTES = 16 * 1024 * 1024;
// Outlives run.mjs's bounds on each harness turn.
const LIFETIME_MS = 300_000;

const script = JSON.parse(readFileSync(process.argv[2], "utf8"));
const requestLog = process.argv[3];
// What note-check's Idle hook tells the agent.
const NUDGE = "note-check: look once more";
let handled = 0;

function log(entry) {
  if (requestLog) appendFileSync(requestLog, JSON.stringify(entry) + "\n");
}

// How many tool results the conversation holds, and the tool names offered.
function progress(path, body) {
  const items = path === "/v1/responses" ? body.input : body.messages;
  const list = Array.isArray(items) ? items : [];
  let results = 0;
  for (const item of list) {
    if (item?.role === "tool") results += 1;
    if (item?.type === "function_call_output") results += 1;
    if (item?.type === "custom_tool_call_output") results += 1;
    if (item?.type === "tool_search_output") results += 1;
    if (item?.role === "user" && Array.isArray(item.content))
      results += item.content.filter(
        (part) => part?.type === "tool_result",
      ).length;
  }
  const tools = (Array.isArray(body.tools) ? body.tools : []).map(
    (tool) => tool?.name ?? tool?.function?.name ?? tool?.type,
  );
  return { results, tools };
}

// The name, and in Codex the namespace, the harness offers the plugin's tool
// `own` under: in the request's tools, or in what Codex's tool search found.
function ownTool(own, body, offered) {
  const name = offered.find((tool) => tool?.endsWith(own));
  if (name) return { name };
  const found = (Array.isArray(body.input) ? body.input : [])
    .filter((item) => item?.type === "tool_search_output")
    .flatMap((item) => item.tools ?? []);
  for (const space of found) {
    const tool = space.tools?.find((entry) => entry?.name?.endsWith(own));
    if (tool) return { name: tool.name, namespace: space.name };
  }
  throw new Error("the harness does not offer " + own);
}

function sse(event, data) {
  return (
    (event ? "event: " + event + "\n" : "") +
    "data: " +
    JSON.stringify(data) +
    "\n\n"
  );
}

function anthropic(step) {
  const head = {
    id: "msg_" + handled,
    type: "message",
    role: "assistant",
    model: "scripted",
    content: [],
    stop_reason: null,
    stop_sequence: null,
    usage: { input_tokens: 1, output_tokens: 1 },
  };
  const block = step
    ? { type: "tool_use", id: "toolu_" + handled, name: step.name, input: {} }
    : { type: "text", text: "" };
  const delta = step
    ? { type: "input_json_delta", partial_json: JSON.stringify(step.input) }
    : { type: "text_delta", text: "done" };
  const event = (type, data) => sse(type, { type, ...data });
  return (
    event("message_start", { message: head }) +
    event("content_block_start", { index: 0, content_block: block }) +
    event("content_block_delta", { index: 0, delta }) +
    event("content_block_stop", { index: 0 }) +
    event("message_delta", {
      delta: {
        stop_reason: step ? "tool_use" : "end_turn",
        stop_sequence: null,
      },
      usage: { output_tokens: 1 },
    }) +
    event("message_stop", {})
  );
}

// Codex's own tools as it offers them: `{ patch }` is apply_patch, freeform
// or a function; `{ shell, escalate }` is its shell tool, by whichever name;
// `{ search }` is its tool search, which loads a plugin's tools.
function codexCall(step, offered) {
  const call_id = "call_" + handled;
  const function_call = (name, args) => ({
    type: "function_call",
    call_id,
    name,
    arguments: JSON.stringify(args),
  });
  if (step.patch !== undefined) {
    const tool = offered.find((entry) => entry?.name === "apply_patch");
    if (tool?.type === "custom")
      return {
        type: "custom_tool_call",
        call_id,
        name: "apply_patch",
        input: step.patch,
      };
    return function_call("apply_patch", { input: step.patch });
  }
  if (step.shell !== undefined) {
    const names = offered.map((entry) => entry?.name);
    const escalation = step.escalate
      ? {
          sandbox_permissions: "require_escalated",
          justification: "conformance",
        }
      : {};
    if (names.includes("exec_command"))
      return function_call("exec_command", { cmd: step.shell, ...escalation });
    if (names.includes("shell_command"))
      return function_call("shell_command", {
        command: step.shell,
        ...escalation,
      });
    return function_call("shell", {
      command: ["bash", "-lc", step.shell],
      ...escalation,
    });
  }
  if (step.search !== undefined)
    return {
      type: "tool_search_call",
      call_id,
      execution: "client",
      arguments: { query: step.search },
    };
  const call = function_call(step.name, step.input);
  return step.namespace ? { ...call, namespace: step.namespace } : call;
}

function responses(step, body) {
  const id = "resp_" + handled;
  const offered = Array.isArray(body.tools) ? body.tools : [];
  const item = step
    ? codexCall(step, offered)
    : {
        type: "message",
        role: "assistant",
        id: "msg_" + handled,
        content: [{ type: "output_text", text: "done" }],
      };
  const usage = {
    input_tokens: 1,
    input_tokens_details: null,
    output_tokens: 1,
    output_tokens_details: null,
    total_tokens: 2,
  };
  const event = (data) => sse(data.type, data);
  return (
    event({ type: "response.created", response: { id } }) +
    event({ type: "response.output_item.done", item }) +
    event({ type: "response.completed", response: { id, usage } })
  );
}

function chat(step) {
  const chunk = (delta, finish = null) =>
    sse(null, {
      id: "chatcmpl-" + handled,
      object: "chat.completion.chunk",
      created: 0,
      model: "scripted",
      choices: [{ index: 0, delta, finish_reason: finish }],
    });
  const reply = step
    ? chunk({
        role: "assistant",
        content: null,
        tool_calls: [
          {
            index: 0,
            id: "call_" + handled,
            type: "function",
            function: {
              name: step.name,
              arguments: JSON.stringify(step.input),
            },
          },
        ],
      }) + chunk({}, "tool_calls")
    : chunk({ role: "assistant", content: "done" }) + chunk({}, "stop");
  return reply + "data: [DONE]\n\n";
}

const SPEAKERS = {
  "/v1/messages": anthropic,
  "/v1/responses": responses,
  "/v1/chat/completions": chat,
};

function page() {
  if (pages) return "https://127.0.0.1:" + pages.address().port + "/page";
  return "http://127.0.0.1:" + server.address().port + "/page";
}

function reply(path, body) {
  const { results, tools } = progress(path, body);
  // A side request (a title, a summary) offers no tools: it gets plain text.
  const planned = tools.length > 0 ? script[results] : undefined;
  // "{PAGE}" in a step is GET /page: over HTTPS when it is served.
  const step =
    planned && JSON.parse(JSON.stringify(planned).replaceAll("{PAGE}", page()));
  if (step?.own) Object.assign(step, ownTool(step.own, body, tools));
  const nudged = JSON.stringify(body).includes(NUDGE);
  log({
    request: handled,
    path,
    results,
    tools,
    nudged,
    body,
    step: step ?? "done",
  });
  return SPEAKERS[path](step, body);
}

function readBody(request) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    request.on("data", (piece) => {
      size += piece.length;
      if (size > MAX_BODY_BYTES) {
        request.destroy();
        reject(new Error("body too large"));
        return;
      }
      chunks.push(piece);
    });
    request.on("error", reject);
    request.on("end", () => {
      let raw = Buffer.concat(chunks);
      if (request.headers["content-encoding"] === "zstd")
        raw = zlib.zstdDecompressSync(raw);
      if (request.headers["content-encoding"] === "gzip")
        raw = zlib.gunzipSync(raw);
      resolve(JSON.parse(raw.toString("utf8")));
    });
  });
}

const server = createServer(async (request, response) => {
  handled += 1;
  const path = (request.url ?? "").split("?")[0];
  if (request.method === "GET" && path === "/page") {
    response.writeHead(200, { "content-type": "text/html" });
    response.end(PAGE);
    return;
  }
  if (handled > MAX_REQUESTS || request.method !== "POST" || !SPEAKERS[path]) {
    response.writeHead(handled > MAX_REQUESTS ? 429 : 404);
    response.end();
    return;
  }
  try {
    const body = await readBody(request);
    const text = reply(path, body);
    response.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
    });
    response.end(text);
  } catch (error) {
    log({ request: handled, path, error: error.message });
    response.writeHead(400, { "content-type": "text/plain" });
    response.end(error.message);
  }
});

// With TLS_KEY and TLS_CERT, GET /page is also served over HTTPS, for a
// fetch tool that only speaks it; its port follows the model's.
const PAGE = "<html><body><p>A page to fetch.</p></body></html>";
const pages = process.env.TLS_KEY
  ? createSecureServer(
      {
        key: readFileSync(process.env.TLS_KEY),
        cert: readFileSync(process.env.TLS_CERT),
      },
      (request, response) => {
        response.writeHead(request.url === "/page" ? 200 : 404, {
          "content-type": "text/html",
        });
        response.end(request.url === "/page" ? PAGE : "");
      },
    )
  : undefined;

server.listen(0, "127.0.0.1", () => {
  if (!pages) {
    process.stdout.write(String(server.address().port) + "\n");
    return;
  }
  pages.listen(0, "127.0.0.1", () => {
    process.stdout.write(
      server.address().port + " " + pages.address().port + "\n",
    );
  });
});

setTimeout(() => {
  server.close();
  server.closeAllConnections();
  pages?.close();
  pages?.closeAllConnections();
}, LIFETIME_MS).unref();
