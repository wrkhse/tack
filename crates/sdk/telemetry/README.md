# Telemetry

What a plugin did, kept in its state folder: one span per tool call and hook
run. The CLI records them, and `<plugin> logs` lists them.

| Module     | Holds                                                           |
| ---------- | --------------------------------------------------------------- |
| `trace.rs` | `Trace`: a new one, or the one a harness's tool call belongs to |
| `span.rs`  | `Running` and `Span`: what ran, when, how long, how it ended    |
| `log.rs`   | `SpanLog`: `spans.jsonl`, appended to and read back             |

```mermaid
flowchart LR
    H["harness<br/>tool call toolu_1"] --> A["plugin a<br/>ToolBefore"]
    H --> B["plugin b<br/>ToolBefore"]
    H -->|"tool call"| A
    A -->|"span, trace 9f2c…"| LA["a/spans.jsonl"]
    B -->|"span, trace 9f2c…"| LB["b/spans.jsonl"]
```

```rust,ignore
let trace = Trace::of_call("claude", "session", "toolu_1");
let running = Running::start(Some(trace), what);
let verdict = answer();
log.append(&running.finish(Outcome::Allow));
```

```bash
filesystem logs
filesystem logs --trace 9f2c4e0b1d7a4c5e8f3a6b2d1c0e9f8a
```

- **One trace across plugins:** a trace id is a hash of the harness, the
  session and the call's own id. The plugin whose tool is called and every
  plugin whose hook sees the call get the same one without talking to another.
- **A new trace:** a tool run from the command line, and a hook whose event
  names no call, such as `Idle` or `Ask`.
- **No content:** a span holds names, times and codes. It never holds an
  argument, a result, a message or a deny's reason.
- **Where:** `$XDG_STATE_HOME/<plugin>/spans.jsonl`, or `~/.local/state`,
  readable by this user alone. At 1 MiB it becomes `spans.1.jsonl`, which
  replaces the one before it.
- **Best effort:** a span that cannot be written is dropped, and the call goes
  on.
