"""Two model providers on this machine, with a key each, for a plugin that changes provider after a failed call."""
import json, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Providers:
    """`answer(provider, body)` gives a status to fail with, a tool call as {name, input}, a list of them, or a text. `asked` has each request
    that offers tools; one without is for a title, and only gets a text."""
    def __init__(self):
        self.asked, self.answer = [], lambda provider, body: "done"
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                provider = self.path.split("/")[1]
                body = json.loads(self.rfile.read(int(self.headers["content-length"])))
                said = "a title"
                if body.get("tools"):
                    outer.asked.append({"provider": provider, "model": body["model"], "key": self.headers["authorization"], "messages": body["messages"]})
                    said = outer.answer(provider, body)
                failed = isinstance(said, int)
                sent = json.dumps({"error": {"message": f"{provider} failed", "type": "test"}}) if failed else chunks(said)
                try:
                    self.send_response(said if failed else 200)
                    self.send_header("content-type", "application/json" if failed else "text/event-stream")
                    self.send_header("content-length", str(len(sent.encode())))
                    self.end_headers()
                    self.wfile.write(sent.encode())
                except BrokenPipeError: pass

            def log_message(self, *_): pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def url(self, provider): return f"http://127.0.0.1:{self.server.server_port}/{provider}/v1"

    def models(self): return [f"{a['provider']}/{a['model']}" for a in self.asked]


def chunks(said):
    """An answer as Chat Completions streams it."""
    call = not isinstance(said, str)
    delta = {"role": "assistant", "content": None if call else said}
    if call: delta["tool_calls"] = [{"index": n, "id": f"call_{n + 1}", "type": "function", "function": {"name": one["name"], "arguments": json.dumps(one["input"])}} for n, one in enumerate(said if isinstance(said, list) else [said])]
    head = {"id": "c", "object": "chat.completion.chunk", "created": 0, "model": "m"}
    parts = [{"choices": [{"index": 0, "delta": delta, "finish_reason": None}]}, {"choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls" if call else "stop"}]},
             {"choices": [], "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}]
    return "".join(f"data: {json.dumps({**head, **part})}\n\n" for part in parts) + "data: [DONE]\n\n"
