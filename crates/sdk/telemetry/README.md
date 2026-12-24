# Telemetry

What a plugin did, kept in its state folder: one span per tool call, hook run
and step. The CLI records them, and `<plugin> logs` lists them.

| Module        | Holds                                                            |
| ------------- | ---------------------------------------------------------------- |
| `trace.rs`    | `Trace`: a new one, or the one a harness's tool call belongs to  |
| `span.rs`     | `Running` and `Span`: what ran, when, how long, how it ended     |
| `step.rs`     | `OpenStep` and `Steps`: what `cx.span` times inside a run        |
| `log.rs`      | `SpanLog`: `spans.jsonl`, appended to and read back              |
| `mark.rs`     | `Marks`: whether two runs had the same arguments, never which    |
| `sink.rs`     | `Sink`, somewhere spans go beside the log, and `file`            |
| `sqlite.rs`   | `sqlite`: a row per span; the `sqlite` feature                   |
| `otlp.rs`     | `otlp` and `axiom`: OpenTelemetry collectors; the `otlp` feature |
| `d1.rs`       | `d1`: a row per span in Cloudflare D1; the `d1` feature          |
| `table.rs`    | The tables `sqlite` and `d1` keep                                |
| `http.rs`     | The request `otlp` and `d1` send, with its token                 |
| `keychain.rs` | A secret's value, from macOS Keychain                            |
| `choice.rs`   | `Sinks`: the plugin's, or the user's in `telemetry.toml`         |
| `export.rs`   | `Exporter`: sends each sink the logged spans it has not had      |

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
note-check logs --hook ToolBefore --outcome deny
filesystem logs --session "$CLAUDE_CODE_SESSION_ID" --outcome fs_denied
```

`logs` lists the spans every given option accepts. It reads the plugin's own
log, which has every span whatever the sinks, until the log rotates. A row's
`session` is a mark, not the harness's id; `--session` takes either. A run
with no tool call behind it, such as `Idle`, has no session.

A plugin times a part of a call with `cx.span`, until the value is dropped or
`end` is given the part's result, which it returns:

```rust,ignore
let ocr = cx.span("ocr").content(format!("{pages} pages"));
let text = ocr.end(cx.exec().run("indra-ocr", &[&file]).await)?;
```

`scripts/record-s3.sh trace` records two plugins in one trace, in an
OpenTelemetry viewer:

![The agent calls todos' todo_write; the viewer shows that call and note-check's ToolAfter in one trace](../../../docs/media/s3-trace.gif)

- **One trace across plugins:** a trace id is a hash of the harness, the
  session and the call's own id. The plugin whose tool is called and every
  plugin whose hook sees the call get the same one without talking to another.
- **A new trace:** a tool run from the command line, and a hook whose event
  names no call, such as `Idle` or `Ask`.
- **Friction:** a span names the friction rules it matched. `otlp` and `axiom`
  send each as a span event named `friction`, with the rule in `tack.rule`;
  `sqlite` and `d1` keep each as a row of the table `friction`.
- **No content:** a span holds names, times and codes. It never holds an
  argument, a result, a message or a deny's reason. A step's `content` is the
  one exception, and only the plugin can add it. Every sink gets it: `otlp` as
  `tack.content`, `sqlite` and `d1` in the table `content`. `logs` shows it
  with `--trace`.
- **Steps:** each is a span below its call's, listed after it. A call keeps its
  first 32 to end, and 2,000 characters of content each. A call that is killed
  or times out keeps none. A step is `ok` unless `end` got a deny: then its outcome is
  the deny's code, such as `exec_failed`. A failed step is no friction of its
  own; the call's outcome decides that.
- **Marks:** beside a span, the log alone keeps short hashes of the session, the
  arguments and a deny's reason, to tell repeats apart. They are made with a
  random key, `marks.key` in the state folder. No sink is given them.
- **Where:** `$XDG_STATE_HOME/<plugin>/spans.jsonl`, or `~/.local/state`,
  readable by this user alone. At 1 MiB it becomes `spans.1.jsonl`, which
  replaces the one before it.
- **Sinks:** a plugin sends its spans on with `.telemetry([…])`, and its user
  replaces that with `<plugin> telemetry`. `sqlite`, `otlp` and `d1` each need
  tack's feature of the same name, so a plugin without them carries neither
  SQLite nor TLS.
- **A sink on the network** gets nothing until the user grants its host:
  `<plugin> grant --host otlp.example.com`. A plain
  `otlp` sends no credentials.
- **A sink's token** is a secret: a Keychain item with the service `tack` and
  the secret's name as its account. The sink reads it as it sends, once the
  user grants the name, and nothing writes it to a file. It goes only over
  https, or to this machine. macOS only so far.

```bash
security add-generic-password -U -s tack -a axiom -w   # asks for the token
sourcefed telemetry --axiom sourcefed
sourcefed grant --host us-east-1.aws.edge.axiom.co --secret axiom

# Any other collector. A value such as "Basic dXNlcjpwYXNz" names its own scheme.
sourcefed telemetry --otlp https://otlp.grafana.net/otlp --secret grafana

# Cloudflare D1, with a token that has its account's D1 Edit permission.
security add-generic-password -U -s tack -a cloudflare -w
sourcefed telemetry --d1 "$ACCOUNT_ID/$DATABASE_ID"
sourcefed grant --host api.cloudflare.com --secret cloudflare
```

- **D1** has no permission for a single database: the token can edit every D1
  database in its account. Nothing deletes old spans, so clear them with
  `DELETE FROM spans WHERE start_ms < …`.

- **Best effort:** a span that cannot be written is dropped, and the call goes
  on.
