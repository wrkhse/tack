# tack: one plugin, every harness

**Status:** S1 to S3 are built and S4 is in progress; the rest is planned. This
page holds what the slices share. What belongs to one slice, with its open
questions, is in that slice's issue; see Slices.

tack makes one agent plugin work in every harness. A developer defines a
plugin once in Rust, builds one binary, and installs it into each harness,
and the same verdict applies wherever a hook came from. Each plugin is its own
program, with its own CLI, its own grants and, when it needs one, its own
daemon. Optional modules add a
sandbox, state, secrets and runtimes for logic in Luau, JavaScript or Python.

## What a person can do

A developer gives agents file tools confined to the folders the user chooses,
in every harness, with one plugin.

```bash
tack build filesystem --target mcp
```

The user installs the plugin's binary, connects it to a harness and grants it
two folders.

```bash
filesystem install claude
filesystem grant --read ~/reference --write ~/work
```

The agent in Claude Code calls `write_file` on `~/work/notes.md` and it
succeeds. On `~/reference/notes.md` it gets
`fs_denied ~/reference/notes.md`. The same plugin behaves the same way in
OpenCode, Pi, Codex and any MCP client.

## The path of a call

```mermaid
sequenceDiagram
    participant H as Harness
    participant A as native plugin<br/>written by install
    participant P as plugin process<br/>sandboxed
    H->>A: tool call write_file
    A->>P: framed call, run id, hop, traceparent
    P-->>A: content "wrote notes.md"
    A-->>H: harness-native result
```

The native plugin, which `<plugin> install <harness>` writes, turns the
harness's call into one framed call and sends it to the
plugin's process: the plugin's daemon when it has one, or a process the
connection starts. The sandbox confines that process to the user's grants.
The reply travels back unchanged, and the native plugin turns it into the
harness's own result. A failure anywhere on the path becomes a named deny; nothing
becomes an implicit allow.

## Core

The core is the frame and the contracts modules build against. It holds no
state, no VM and no process.

| Part      | What it holds                                    |
| --------- | ------------------------------------------------ |
| frame     | the framed call and reply, run id, hop and trace |
| verdict   | allow, deny, rewrite, annotate and drop          |
| hook      | the hook registry and each hook's payload        |
| contracts | `Module`, `Launcher`, `Store` and `Runtime`      |

When several plugins answer one hook, the strictest verdict wins: deny, then
drop, rewrite, annotate and allow.

## Defining a plugin

A plugin is a value built in Rust with `plugin(name)`, from the `sdk` module.
Its own methods cover tools, hooks, agents and files. Everything another
module adds goes through `register`.

```rust
use tack::{hook, plugin, tool, Plugin, ToolKind};

pub fn definition() -> Plugin {
    plugin("notes")
        .tools([tool!(read_note)])
        .hooks([hook!(check_note).only([ToolKind::Write])])
        .files(["rules"])
}
```

`tack build` calls `definition()` and checks the result. A duplicate tool
name, a hook handled but never defined, a module registered twice, a module's
feature enabled but never registered, or a plugin that needs a daemon without
registering one fails the build with its name.

### `Plugin`

```rust
// Names the plugin's binary and its folders.
plugin("sourcefed")
    // Shown by harnesses and the CLI.
    .describe("Watches issues, pull requests and threads")
    // What agents, programs and people can call.
    .tools([tool!(monitor_create), tool!(monitor_list)])
    // Hooks this plugin answers.
    .hooks([hook!(note_event)])
    // A hook this plugin defines, which any plugin may answer.
    .define::<EventBefore>()
    // Profiles, generated as each harness's own agent.
    .agents([triager])
    // Folders of files, gathered from the crate, the user and the project.
    .files(["rules", "sources"])
    // Grants the CLI offers the user.
    .suggest([Grant::host("api.github.com")])
    // Where spans and logs go; the log file when unset.
    .telemetry([sqlite("~/.local/state/sourcefed/traces.db")])
    // An extension, such as a daemon or a store.
    .register(daemon())
```

### `Tool`

A tool is an async function that takes its arguments, `Cx` and the access it
uses, marked `#[handler]`. `tool!` makes a `Tool` from it, named after the
function and described by its doc comment. Every tool is the same type, so a
plugin lists its tools in a plain array.

```rust
// A tool named write_file, listed only when what it takes is granted.
tool!(write_file)
```

A handler without a doc comment does not compile, and `describe` replaces
the description. Each field's doc comment describes that field. A tool whose
needs include no write is marked read-only over MCP.

```rust
#[derive(Deserialize, Schema)]
struct ReadText {
    /// The file's path, inside a granted folder.
    path: tack::Path,
}

/// Read a file as UTF-8 text
#[handler]
async fn read_text_file(args: ReadText, _: Cx, files: ReadFiles) -> Result<Content, Deny> {
    let text = files.read_to_string(&args.path).await?;

    Ok(Content::text(text))
}
```

Each tool reaches three audiences from one definition: an agent calls it as a
tool, a program as a client method, and a person as a command of the plugin's
CLI.

### Hooks

A hook is an event with a payload, such as `ToolBefore`, `ToolAfter` or one a
plugin defines by deriving `Hook`. A handler is an async function whose first
parameter is the payload, and it returns a verdict. `hook!(steer)` answers
`ToolAfter` when `steer` takes a `ToolAfter`.

```rust
async fn steer(call: ToolAfter, cx: Cx, http: Http) -> Result<Verdict, Deny> { … }
```

`ToolBefore` and `ToolAfter` fire once per tool call in the harness, for
every tool.

```rust
use tack::{hook, ToolKind};

// Answers the hook named by steer's payload type.
hook!(steer)
    // For a tool hook, only these kinds of harness tool reach steer.
    .only([ToolKind::Write, ToolKind::Edit])
    // Runs after the call; its verdict is ignored.
    .observe()
    // May run 5 minutes, in place of the default 60 s.
    .limit_secs::<300>()
```

With `.only`, the plugin is skipped for every other tool and costs nothing
there. With `.observe()`, the harness never waits for the handler, which suits
hooks that only record, such as a history plugin's.

A tool or hook runs for at most 60 s unless it declares more with
`.limit_secs::<N>()`. Past 600 s the plugin does not build: the compiler
names `call_limit_out_of_range`. At the limit the handler has a second to clean
up, then its worker is killed; each native plugin and harness waits the limit
and 15 s more, so the call's own `deadline_passed` reaches the agent.

A failing handler of an event hook keeps the event and logs the failure; a
failing handler of a tool hook denies the call.

### Plugin hooks

Hooks come in two kinds, and any plugin may handle either.

| Kind        | Defined by                          | Example                 |
| ----------- | ----------------------------------- | ----------------------- |
| core hook   | tack, the same in every harness     | `ToolBefore`, `Idle`    |
| plugin hook | a plugin, at its own decision point | `sourcefed.EventBefore` |

A plugin defines a hook by deriving `Hook` on its payload, declares it with
`.define`, and runs it at its decision point with `cx.hook`.

```rust
#[derive(Hook, Serialize, Deserialize)]
pub struct EventBefore {
    pub monitor: MonitorId,
    pub event: Event,
}

plugin("sourcefed").define::<EventBefore>()
```

```rust
let verdict = cx.hook(EventBefore { monitor, event }).await?;
```

A plugin hook's full name is `<plugin>.<Hook>`. When the defining plugin's
daemon starts, it publishes each hook's name and JSON schema to the plugin
registry. Other plugins handle it by that name from a script, so they need no
crate from the defining plugin, and `gen` types the payload from the
published schema.

```mermaid
flowchart LR
    S["sourcefed<br/>defines EventBefore"] -->|"name + schema"| R[("plugin registry")]
    R -->|"typed declarations"| C["chauffeur<br/>rules/triage.luau"]
    S -->|"cx.hook, the event"| C
    C -->|"drop, annotate or allow"| S
```

| Concern                | Rule                                                   |
| ---------------------- | ------------------------------------------------------ |
| Handling it            | a script names the hook; see Scripts and config        |
| Changing a handler     | saving the script changes the handler at the next call |
| Defining plugin absent | the handler is never called; the handling plugin loads |
| Payload off-schema     | the handler gets a named error and the event is kept   |
| Project scripts        | handle another plugin's hook only in a trusted project |
| Breaking change        | a new hook name; the old name keeps its schema         |

A plugin handles its own hooks and core hooks with `hook!(f)` in Rust, or
from a script.

### `Cx`

Every tool, handler and task takes a `Cx`, built fresh for each call. It
carries the call's run id, hop count, trace and project folder, the plugin's
files merged for that project, and a handle to each registered module. Files
outside the plugin, programs and hosts are reached through capabilities, taken
as arguments after it; see Needs and grants.

```rust
// Run id, hop count, session and project folder.
let call = cx.call();

// The merged files; see Files.
let rule: Rule = cx.files().get("rules/pnpm-only")?;

// Runs a hook the plugin defines.
cx.hook(EventBefore { monitor, event }).await?;

// An action; see Actions.
cx.send(session, message).await?;

// How long a call has left; a task has no deadline.
let left = cx.time_left();

// Waits; an error once the run is cancelled, which ends a task's loop.
cx.sleep(MINUTE).await?;

// A child span of the call's trace. It ends when dropped, or with a result.
let page = cx.span("poll").end(poll(&url).await)?;

// Documents of type Monitor; only with the store extension.
let monitors = cx.store::<Monitor>().all().await?;
```

A module's methods exist only with its Cargo feature, so a plugin without
`store` cannot call `cx.store()`.

A call past its deadline has failed with `deadline_passed`, whatever it
returns. `cx.cancelled()` returns at the deadline, or when a daemon stops its
tasks, and the handler then has a moment to clean up. A test gives a handler
`TestClock`'s `Cx`, so an hour of a task takes no time.

### Actions

An action is something a plugin asks the harness to do: run a subagent,
start a session, send to one, stop one or ask the user. Its replay policy
says what happens when a call repeats after a restart: `Safe` runs it again,
`Once` skips it and `Report` returns the first result.

```rust
cx.send(session, message).replay(Replay::Once).await?;
```

### Files

A plugin names its folders, and each folder is gathered from three layers in
order. `.files(["rules"])` in sourcefed reads:

| Layer   | Where                                    | Reloads on save       |
| ------- | ---------------------------------------- | --------------------- |
| crate   | `rules/` in the plugin's crate, built in | under `tack dev` only |
| user    | `~/.config/sourcefed/rules/`             | yes                   |
| project | `.sourcefed/rules/` in a trusted project | yes, once trusted     |

The user's and project's roots are always `~/.config/<plugin>/` and
`.<plugin>/`. Layers cascade by kind of file:

- **Scripts** are identified by their path in the folder. A later layer
  replaces a script only at the same path; scripts with other names add to the
  folder, so a user's `rules/my-check.luau` runs beside `rules/steer.luau`.
- **Config files** with the same path merge by key: tables merge deeply, a list
  replaces the list below it, and a key set to `null` removes it. The crate's
  `level = "warn"` under a user's `level = "deny"` reads as `"deny"`, and
  every other key keeps the crate's value. `sdk`'s `config` module merges them;
  tack only orders the layers.

tack reads no file's meaning. It hands each file to the runtime registered for
its extension (`.json`, `.yaml` and `.toml` to `sdk`'s `config`, `.luau` to `luau`,
`.js` to `js`, `.py` to `python`) and injects the result into `cx`. The plugin
decides what each file is for. In `~/.config/<plugin>/`, `grants.toml`,
`telemetry.toml` and `store.toml` are reserved: tack writes them and hands
none to a runtime.

```rust
let files = cx.files();

// The names of the merged files in a folder.
let names = files.list("rules/")?;

// A config file's value as a type.
let rule: Rule = files.get("rules/pnpm-only")?;

// A script, called by function name with an input.
let verdict = files.code("rules/steer.luau")?.call("check", &call).await?;

// Which layer a file, or a config file's key, came from: crate, user or project.
let layer = files.layer("rules/pnpm-only")?;
let level = files.layer_of("rules/pnpm-only", "level")?;
```

The plugin's tack code reads the files and passes their contents to the
sandboxed process, so the sandbox grants no access to the three folders, and
the process cannot change its own files or grants. A file that fails to load
keeps its last loaded version and reports the error.

A project's layer comes from a repository, so it loads only after the user
trusts it with `<plugin> trust <folder>`; a changed file asks again. A plugin
can use `.layer(name)` to limit what a project's files may do.

### Scripts and config

A file in a plugin's folders is either config or a script, by its extension.
Config is a value the plugin's Rust reads, loaded by `sdk` with no extension; a script is code that runs in a
runtime extension.

| Extension                 | Runtime  | Runs in                                    |
| ------------------------- | -------- | ------------------------------------------ |
| `.toml`, `.yaml`, `.json` | `config` | nothing runs; the plugin reads the value   |
| `.luau`                   | `luau`   | the plugin's process, with limits per call |
| `.js`                     | `js`     | the plugin's process, with limits per call |
| `.py`                     | `python` | its own sandboxed process, one per script  |

A script returns its hooks by name, and any other functions the plugin calls
with `files.code(name).call(function, input)`. Its `cx` is the call's `Cx`:
the same grants, files and trace, and nothing the plugin was not granted.
`gen` writes declarations for each runtime (`.d.luau`, `.d.ts`, `.pyi`)
from the plugin's types, the hooks in the registry and the plugin's own
script modules, such as `@chauffeur`.

The same rule, Chauffeur's triage of sourcefed events, in both forms:

**Config**, which Chauffeur's Rust interprets. The same keys work in YAML and
JSON.

```toml
# ~/.config/chauffeur/rules/triage.toml
on = "sourcefed.EventBefore"
drop_bots = true
question = "Does this event block the agent's work?"
then = { annotate = { priority = "high" }, above = 0.7 }
```

**Luau**

```lua
-- ~/.config/chauffeur/rules/triage.luau
local tack = require("@tack")
local chauffeur = require("@chauffeur")

return {
    hooks = {
        ["sourcefed.EventBefore"] = function(hook, cx)
            if hook.event.author.bot then
                return tack.verdict.drop("bot comment")
            end

            local question = "Does this event block the agent's work?"
            local urgent = chauffeur.judge(cx, question, hook.event)

            if urgent:yes(0.7) then
                return tack.verdict.annotate({ priority = "high" })
            end

            return tack.verdict.allow()
        end,
    },
}
```

[S11](https://github.com/wrkhse/tack/issues/189) shows it in JavaScript and Python.

Config suits rules a user tunes; a script suits logic. A runtime loads a file
only when its extension is registered: without `python()`, a `.py` file
reports a load error and the rest still load.

### Needs and grants

A tool, handler or task takes each kind of access it uses as an argument, up to
three, after its `Cx`. Taking one declares its need, so there is no separate
list to keep in step with the code; the user grants where.

```rust
async fn ocr_pdf_reads(
    call: ToolAfter,
    cx: Cx,
    pdfs: ReadFiles,
    cache: WriteFiles,
    exec: Exec,
) -> Result<Verdict, Deny> { … }
```

```rust
// Reads in every granted folder.
let text = pdfs.read_to_string(&path).await?;

// Writes in the folders granted for writing, and reads them back.
cache.write(&cached, &text).await?;

// Runs a granted program.
let text = exec.run("indra-ocr", &[&file]).await?;

// HTTP to granted hosts, with granted secrets.
let pr = http.get(url).secret(GITHUB).send().await?;
```

A write through `ReadFiles` does not compile, and one outside the granted
folders returns a named deny. A plugin's code can still call the standard
library, so the sandbox, not the argument, is what confines it. A test gets a
capability from `ReadFiles::given()`.

Each capability stands for one `Need`. Secrets are the exception: the plugin's
`.secrets([…])` list declares them, and a request names the one it uses.

```rust
#[non_exhaustive]
pub enum Need {
    FsRead,
    FsWrite,
    Net,
    Secret,
    Exec,
}
```

| Declared by     | Need      | The user grants                         | Flag                    |
| --------------- | --------- | --------------------------------------- | ----------------------- |
| `ReadFiles`     | `FsRead`  | folders to read                         | `--read ~/reference`    |
| `WriteFiles`    | `FsWrite` | folders to write                        | `--write ~/work`        |
| `Http`          | `Net`     | hosts to reach                          | `--host api.github.com` |
| `.secrets([…])` | `Secret`  | secrets to use, by name, never by value | `--secret github`       |
| `Exec`          | `Exec`    | programs to run                         | `--exec /usr/bin/git`   |

A secret is named by a handle, never a string, so a misspelt name fails to
compile. The handle holds the name only; the value never reaches the plugin's
code, because the daemon adds it to the request.

```rust
use tack::{secret, SecretName};

const GITHUB: SecretName = secret!("github");

plugin("sourcefed").secrets([GITHUB])
```

Scripts get the same handles as `secrets.github`, typed by `gen`'s
declarations.

Grants live in the plugin's home, written by its CLI.

```toml
# ~/.config/sourcefed/grants.toml
hosts = ["api.github.com"]
secrets = ["github"]
```

| Grant changed        | Takes effect                                      |
| -------------------- | ------------------------------------------------- |
| hosts                | at once: the daemon's egress proxy holds the list |
| secrets              | at once: the daemon adds them to each request     |
| folders and programs | after the process restarts, once calls finish     |

A sandboxed process reaches the network only through its daemon's egress
proxy, so a plugin that declares `Net` has a daemon, and a host grant changes
without a restart. Folders and programs are fixed in the sandbox when the
process starts. `/dev/null` needs no grant, so a granted script can discard
output.

#### Asking for a grant

A plugin that declares `Net` may reach any host the user grants, so a new host
needs no new build. When a sourcefed user saves a Linear source, its first
poll asks for `api.linear.app`.

```mermaid
sequenceDiagram
    participant S as linear.luau
    participant D as sourcefed daemon
    participant H as Harness
    S->>D: http get api.linear.app
    D->>H: ask "sourcefed wants api.linear.app"
    H-->>D: yes, always
    D->>D: add to grants.toml
    D-->>S: response
```

- **With a session:** the daemon asks the user through the harness. "Always"
  writes the grant; "once" allows that request only.
- **Without one:** the request gets `host_not_granted: api.linear.app`, and
  `sourcefed grant` lists it as asked until the user answers.

## The plugin's CLI

Every plugin builds into one binary named after it, and that binary is its
CLI. tack generates the CLI from the definition: every plugin has the core
commands, each registered module adds its own, and each tool is a command.
`sdk` builds it on [incur](https://github.com/wevm/incur), so every command
also gets `--format` (TOON by default for agents, JSON, YAML, Markdown,
JSONL), `--json`, `--schema`, `--filter-output`, `--token-limit` and
`--llms`, a manifest for agents.

Every command follows one pattern. With no arguments it lists; with arguments
it sets; `--remove` undoes what the same arguments set.

| Command             | From     | What it does                                   |
| ------------------- | -------- | ---------------------------------------------- |
| `install [harness]` | `sdk`    | connects the plugin to a harness               |
| `grant`             | `sdk`    | lists, gives or removes grants; answers asks   |
| `trust [folder]`    | `sdk`    | lists, trusts or untrusts a project's files    |
| `mcp`               | `sdk`    | serves the plugin over MCP on stdio            |
| `skills add`        | `sdk`    | writes a skill per tool that runs the CLI      |
| `logs`              | `sdk`    | the plugin's log and spans; `--follow`         |
| `telemetry`         | `sdk`    | lists, adds or removes telemetry sinks         |
| `daemon`            | `daemon` | runs the daemon; `--service`, `--listen <url>` |
| `restart`           | `daemon` | restarts the process once its calls finish     |
| `store`             | `store`  | lists or sets where documents are kept         |
| `store export`      | `store`  | writes its documents as JSON; `import` reads   |
| `<tool-name>`       | `sdk`    | calls a tool, with flags from its arguments    |

```bash
sourcefed grant
```

```text
need     grant            state
Net      api.github.com   granted
Net      api.linear.app   asked 2m ago
Secret   github           granted
Secret   slack            suggested
```

```bash
sourcefed grant --host api.linear.app
sourcefed grant --host api.linear.app --remove
sourcefed monitor-create --url https://github.com/wrkhse/tack/pull/183
```

Giving a grant that was asked answers the request, and removing one that was
asked refuses it, so the plugin is not asked again. Suggested grants come from
`.suggest` and wait for the user like asked ones.

```bash
sourcefed install
```

```text
harness    state       path
opencode   installed   ~/.config/opencode/plugin/sourcefed.js
claude     -
```

MCP is a connection from the first slice: every plugin serves its tools over
stdio MCP, each tool listed by name with its full schema. `skills add` is the
lighter connection: each tool becomes an Agent Skill that tells the agent to
run `<plugin> <tool>` through its shell, so a harness loads a tool's schema
only when it uses it. A denied call returns its named deny as the command's
error code in both.

The CLI runs as the user, outside the sandbox, so installing a plugin's binary
trusts it as any installed program is trusted. The sandbox confines the
plugin's handlers, which run in their own process.

## UI

The `ui` extension shows a plugin's state in the harness: a status line, a
toast, a panel, a dialog or a card in the transcript. A plugin describes it
once in templates, and each native plugin renders it with its harness's own
elements. A button runs its tool through the normal path, with the tool's
grants. [S8](https://github.com/wrkhse/tack/issues/195) holds the design.

## Daemons

A plugin needs a daemon only for what outlives one call: a task, `Net`, or
hooks from other plugins. Each plugin with one runs its own; daemons never
share a process.

| Plugin                 | Its process                               | Example    |
| ---------------------- | ----------------------------------------- | ---------- |
| tools only             | the connection's, once per session        | filesystem |
| a task, or `Net`       | its daemon's, shared by every session     | sourcefed  |
| handles another's hook | its daemon's, so that plugin can reach it | Chauffeur  |

A daemon is the plugin's binary in daemon mode: tack's supervisor, unsandboxed,
which holds the grants, secrets and egress proxy, and starts the plugin's
handlers as a sandboxed worker through the `Launcher`. A crash or upgrade of
one plugin touches no other.

Each task has a worker of its own. One that fails starts again after 1 s, then
twice as long each time up to 5 minutes; the fifth failure within 10 minutes
ends it, and the other tasks go on. A stopping daemon gives its tasks 5 s to
finish.

```bash
sourcefed daemon --service
```

`--service` installs the daemon as a launchd or systemd user service, and
`--service --remove` uninstalls it.

### Hooks across plugins

Each running daemon registers its socket at
`~/.local/state/tack/plugins/<name>.sock`. When sourcefed runs
`cx.hook(EventBefore)`, its daemon calls every running plugin that handles
`sourcefed.EventBefore` and combines their verdicts. A plugin that is not running is
skipped, as one that is not installed.

```mermaid
sequenceDiagram
    participant S as sourcefed daemon
    participant R as ~/.local/state/tack/plugins
    participant C as chauffeur daemon
    S->>R: who handles sourcefed.EventBefore?
    R-->>S: chauffeur.sock
    S->>C: EventBefore, traceparent
    C-->>S: verdict drop
```

### Remote daemons

A daemon can also listen on a URL, for plugins on other machines.
[S11](https://github.com/wrkhse/tack/issues/189) holds the design.

## Workspaces

Agents work in a workspace by default: a mounted, writable copy of the project
on a branch of its own. Whatever writes a file, a tool, `sed`, Python or a
kernel, the workspace holds the change, so tack knows what each call wrote
without guessing from the tool's name.

`workspaces` is a plugin that comes with tack, and every other plugin sees
workspaces through hooks: `ToolAfter` carries the changed files. They are
absent, not empty, when the session has no workspace, so a plugin works in both.

```rust
if let Some(changes) = call.changes() {
    for change in changes {
        // The path in the project, and added, modified or removed.
        check(change.path(), change.kind())?;
    }
}
```

[Workspaces](https://github.com/wrkhse/tack/issues/239) holds the design, its checks and its known risks.

## Telemetry

Every call is traced. One trace follows a tool call from the harness through
the native plugin, the plugin, and any hook it runs in another plugin. A
harness calls each plugin on its own, so its trace id is a hash of the
harness, the session and the call's id, and every plugin that sees the call
derives the same one. A call one tack process makes to another carries a W3C
`traceparent` in its frame. Each call, hook and task is a span, and
`cx.span(name)` adds a child span. It ends as `ok`, or with the code of the
deny given to `.end(result)`.

A span records what ran: its hook or tool, timing, verdict, plugin and trace
ids. It holds no message, payload or file content unless the plugin adds it
with `cx.span(name).content(…)`, so a remote sink receives no transcripts.
A call keeps its first 32 child spans, with up to 2,000 characters of content
each; one that is killed or times out keeps none.

Every span goes to the plugin's log file, read with `logs`, which filters by
`--hook`, `--outcome`, `--session` and `--trace`. A plugin sends its
spans on to other sinks with `.telemetry`.

```rust
use tack::telemetry::{otlp, sqlite};

plugin("sourcefed").telemetry([
    otlp("https://otlp.example.com/v1/traces"),
    sqlite("~/.local/state/sourcefed/traces.db"),
])
```

```rust
plugin("sourcefed").telemetry([
    // JSON lines, one span or log record each.
    file("~/traces.jsonl"),
    // One table for spans and one for logs.
    sqlite("~/.local/state/sourcefed/traces.db"),
    // An OpenTelemetry collector, such as Grafana's or Axiom's.
    otlp("https://otlp.example.com/v1/traces"),
    // The same, with its token from a secret.
    otlp_with("https://otlp.grafana.net/otlp", GRAFANA),
    // Axiom in US East 1, with the token from the axiom secret.
    axiom("sourcefed"),
    // A Cloudflare D1 database, with the token from the cloudflare secret.
    d1("<account id>/<database id>"),
    // Anything the plugin implements as a Sink.
    Box::new(MySink),
])
```

Sinks are fed from the log by a short process of their own, so no call waits
for a sink. It starts after a call, waits a second to gather a burst, and sends
each sink what it has not had, in batches. A sink that fails gets the same
spans after the plugin's next call, until the log rotates, and `telemetry`
shows why it failed.

The user can replace the plugin's choice from its CLI, and the choice lands in
`telemetry.toml` in the plugin's home, the second reserved name beside
`grants.toml`.

```bash
sourcefed telemetry --otlp https://otlp.grafana.net/otlp --secret grafana
sourcefed telemetry --axiom sourcefed
sourcefed telemetry --d1 "$ACCOUNT_ID/$DATABASE_ID"
sourcefed telemetry --sqlite ~/traces.db --remove
# Only the log.
sourcefed telemetry --off
# The plugin's own choice again.
sourcefed telemetry --remove
```

Sinks run in the plugin's tack code, outside the sandbox, so a span's
attributes could carry what a handler read. A sink that sends over the
network therefore needs a `Net` grant for its host, as any request does.

`sqlite`, `otlp` and `d1` are Cargo features of `tack`, so a plugin that uses
none carries no SQLite and no TLS. A URL that holds a password is refused: a
collector's token comes from a secret, granted by name like any other. Until
`secrets` lands in S5, a sink reads it from macOS Keychain only, from the item
with the service `tack` and the secret's name as its account.

### Friction

Friction is where a plugin is harder to use than it should be. Telemetry finds
it with rules matched against spans as they finish, and records each match as
an entry in [frog](https://github.com/wevm/frog)'s format. It only records:
it never blocks, slows or stops a call.

| Rule               | Matches                                               |
| ------------------ | ----------------------------------------------------- |
| plugin fault       | a panic, timeout, sandbox refusal or upstream error   |
| recurring deny     | the same named deny 3 times in one session            |
| rejected arguments | arguments that fail the tool's schema                 |
| repeated call      | the same call 5 times in one session, also in a cycle |
| the plugin's own   | a condition the plugin adds with `.friction(rule)`    |

```rust
plugin("chauffeur").friction([Rule::repeated_calls(5).except("monitor_status")])
```

The first four are on in every plugin. A plugin's own rule replaces the one of
the same name. Repeats are matched by short hashes of the arguments, session
and deny reason, made with a random key that stays in the plugin's state
folder.

The agent reports what it notices with `friction_log`, a tool every plugin
has. Both kinds go to the `friction` sink:

- An entry belongs to the plugin, never the project being worked on, so it
  goes to the plugin's state folder. frog publishes it to the plugin's repo
  only where that repo has opted in.
- Repeats are one entry with a count, keyed by plugin version, tool and
  error code. It stays until it is removed, even when a newer version no
  longer matches.
- An entry holds no arguments or output unless the plugin includes them, and
  secrets are always removed. Until `secrets` lands in S5, nothing removes one
  from a `friction_log` report: the tool only asks the agent to leave it out.
- Rule matches also reach every other sink: `otlp` and `axiom` as span events,
  `file` in the span's line, `sqlite` and `d1` in a table named `friction`.
  What an agent wrote in a report stays on the machine.

```bash
chauffeur friction
chauffeur friction 20261207101500-repeated-calls --remove
```

## Modules

`sdk` is always present: it holds the plugin definition, `Cx`, the CLI, the
MCP server, generated skills and telemetry. Inside `sdk` each of these is its
own module with one job, built the same way as the optional ones. Every other
module is one Cargo feature, re-exported as `tack::<module>`. Modules never
import each other: each implements the core's contracts, and the plugin's
definition assembles the ones it registers.

```mermaid
flowchart TB
    Core["core<br/>frame, verdict, hook registry, contracts"]
    Sdk["sdk<br/>plugin, Cx, CLI, MCP, skills, telemetry"] --> Core
    Run["daemon, sandbox"] --> Core
    State["store, secrets"] --> Core
    Runtimes["luau, js, python"] --> Core
    Reach["gen, client, transports"] --> Core
    Show["ui, bench"] --> Core
```

| Module       | What it does                                                      | Always |
| ------------ | ----------------------------------------------------------------- | ------ |
| `sdk`        | `Plugin`, `tool!`, hooks, actions, `Cx`, CLI, MCP, skills, traces | yes    |
| `daemon`     | the plugin's own long-running process                             |        |
| `sandbox`    | starts the plugin's worker under its grants, via `nono`           |        |
| `store`      | typed documents with migrations, kept across restarts             |        |
| `secrets`    | secret values from Keychain, 1Password or environment             |        |
| `luau`       | Luau scripts: limits, scoped `require`, typed globals             |        |
| `js`         | JavaScript scripts                                                |        |
| `python`     | Python scripts, each in its own sandboxed process                 |        |
| `gen`        | Luau, TypeScript and Python declarations for scripts              |        |
| `client`     | a generated Rust and TypeScript client for programs               |        |
| `transports` | HTTP and SSE, for remote daemons and clients                      |        |
| `ui`         | templates rendered as each harness's own UI                       |        |
| `bench`      | runs a harness with and without the plugin, and compares          |        |

`client` is generated from a plugin's tools, so atelier creates a sourcefed
monitor with the same `monitor_create` an agent uses.

```rust
let sourcefed = sourcefed_client::connect().await?;

sourcefed.monitor_create(MonitorCreate { url, session }).await?;
```

Each module's builder has its own methods.

```rust
plugin("sourcefed")
    // Memory, time and call limits for the process, and a long-running
    // task, restarted if it fails.
    .register(daemon().limits(limits).task(run))
    // Runs without the sandbox, reported on every start.
    .register(sandbox().unsandboxed())
    // Keeps documents of type Monitor across restarts.
    .register(store().documents::<Monitor>())
    // Memory and time limits for each script call.
    .register(luau().limits(limits))
    .register(js().limits(limits))
    // Memory and time limits for each Python process.
    .register(python().limits(limits))
```

### `Extension`

One trait, `Extension`, is implemented by `sdk`'s own parts and by every
crate outside it. The names differ by where the code lives: inside `sdk`, the
CLI, MCP, skills and telemetry are called modules; outside it, tack's optional
crates (`daemon`, `store` and the rest) and third-party crates are called
extensions. `.register` takes an `Extension`, and each adds its CLI commands
through `Commands`, a seam owned by `sdk`, so none imports incur.

```rust
impl Extension for Daemon {
    fn name(&self) -> &'static str {
        "daemon"
    }

    fn commands(&self, cli: &mut Commands) {
        cli.add("daemon", "runs the daemon", run_daemon)
            .add("restart", "restarts once calls finish", restart);
    }
}
```

```rust
// A command; the handler takes typed arguments and the Host that runs the
// plugin's tasks, and returns a value or a Failure.
cli.add("restart", "restarts once calls finish", restart);

// A nested group: store export and store import.
cli.group("store", "the store's documents")
    .add("export", "writes documents as JSON", export)
    .add("import", "reads documents from JSON", import);
```

- Every tool is also a command named after it, running the same handler as
  MCP, skills and the native plugins.
- A command whose name clashes with a tool or another extension's command
  fails the build, naming both owners.
- Extension commands are for people and scripts: `--mcp` and `skills add`
  list only tools.

### Where `store` keeps documents

`store` keeps typed documents in one backend, chosen like a telemetry sink: the
plugin sets a default, SQLite when unset, and the user overrides it from the
plugin's CLI. [S5](https://github.com/wrkhse/tack/issues/185) lists the backends.

### What a missing module means

| Registered                  | Result                                           |
| --------------------------- | ------------------------------------------------ |
| no `sandbox`                | the build fails unless `sandbox().unsandboxed()` |
| a script, no runtime for it | the file reports a load error; others still load |
| no `store`                  | state lives in a temporary folder                |
| no `secrets`                | a `Secret` need cannot be granted                |
| a need for a daemon, none   | the build fails and names the reason             |

### The launch contract

`Launcher` is the seam between running a process and confining it. The daemon
describes what the worker needs and never builds a sandbox policy.

```rust
pub struct Needs {
    pub executable: PathBuf,
    pub connect_back: PathBuf,
    pub state: PathBuf,
    pub grants: Grants,
}

pub trait Launcher {
    fn launch(&self, command: Command, needs: &Needs) -> Result<Child, Deny>;
}
```

The core's plain launcher starts the process as it is. The sandbox module's
launcher turns `Needs` into a `nono` capability set and starts the process
through `tack-exec`, a separate binary, so `nono` stays out of the daemon's
process.

## tack's CLI

tack's own CLI builds plugins and nothing else.

| Command                            | What it does                                 |
| ---------------------------------- | -------------------------------------------- |
| `tack build <plugin> --target mcp` | checks the plugin, builds it and `tack-exec` |
| `tack dev <plugin>`                | runs it from its project, reloading on save  |

```bash
tack build fixtures/filesystem --target mcp --out dist
```

```text
dist/filesystem
dist/tack-exec
```

The built binary checks its own definition before anything is copied, and a
failed check names the plugin and the problem, such as
`filesystem: tool write_file declared twice`. Each harness gets the plugin
from the binary itself: `dist/filesystem install claude`.

## Native plugins

`<plugin> install <harness>` writes the plugin into each harness in the
harness's own form, and that native plugin relays the harness's events to the
plugin as framed calls, failing closed.

Each carries the hooks below and the plugin's tools. Claude Code gets the tools
on session start, and Codex over stdio MCP.

Each hook in the registry maps to one harness event, or to none.

| Hook         | OpenCode              | Claude Code   | Codex         | Pi              |
| ------------ | --------------------- | ------------- | ------------- | --------------- |
| `ToolBefore` | `execute.before`      | `PreToolUse`  | `PreToolUse`  | `tool_call`     |
| `ToolAfter`  | `execute.after`       | `PostToolUse` | `PostToolUse` | `tool_result`   |
| `Prompt`     | `prompt`              | `UserPrompt…` | `UserPrompt…` | `input`         |
| `Message`    | `text.ended`          | `Stop`        | `Stop`        | `message_end`   |
| `Idle`       | `execution.succeeded` | `Stop`        | `Stop`        | `agent_settled` |
| `Ask`        | `permission.asked`    | `Permission…` | `Permission…` | none            |
| `ToolList`   | `tool.transform`      | none          | none          | none            |
| `Models`     | `model.transform`     | none          | none          | none            |

`UserPrompt…` is `UserPromptSubmit` and `Permission…` is
`PermissionRequest`. OpenCode's `text.ended` and `execution.succeeded` are
the `session.` events of those names.

A hook's `.only` names harness tools by kind, and each native plugin maps the
kind
to its harness's own tools. A tool that does two things, such as Codex's
`apply_patch` or OpenCode's `patch` (its file tool for GPT models), maps to both kinds, and the payload says which happened.

| `ToolKind` | OpenCode         | Claude Code    | Codex         | Pi      |
| ---------- | ---------------- | -------------- | ------------- | ------- |
| `Read`     | `read`           | `Read`         | none          | `read`  |
| `Write`    | `write`, `patch` | `Write`        | `apply_patch` | `write` |
| `Edit`     | `edit`, `patch`  | `Edit`         | `apply_patch` | `edit`  |
| `Shell`    | `shell`          | `Bash`         | `Bash`        | `bash`  |
| `Fetch`    | `webfetch`       | `WebFetch`     | none          | none    |
| `Search`   | `grep`           | `Grep`, `Glob` | none          | `grep`  |

`ToolKind::Named("…")` matches one tool by its exact name, in harnesses that
have it, such as an MCP tool. S2 checked every cell against each harness.
Claude Code turns `Grep` and `Glob` off by default on macOS and Linux, where
searches run as `Bash`; `--allowedTools` (or `--tools`) brings them back, as
do subagents that list them, Windows and its Code Mode.

`Message` carries the user's text from `Prompt`'s event and the agent's text
from the end of its turn: Codex's and Claude Code's `Stop` give
`last_assistant_message`, OpenCode's `text.ended` gives `text`, and Pi's
`message_end` counts only an assistant message with text. A hook a harness lacks is reported by `install`,
and a plugin that needs it installs into that harness without it.

An `Idle` hook answers `Nudge::say(text)`, and the agent reads the text and
takes one more turn. A user message gets at most one nudge: `Idle` carries
`nudged`, and tack drops a second one.

| Harness     | How a nudge arrives                                                  |
| ----------- | -------------------------------------------------------------------- |
| OpenCode    | `session.synthetic`; not to a subagent, nor in `run --standalone`    |
| Claude Code | `Stop`'s `additionalContext`; `stop_hook_active` is `nudged`         |
| Codex       | `Stop`'s `decision: "block"` and reason; `stop_hook_active` as above |
| Pi          | `sendMessage` with `triggerTurn`; not after an aborted turn          |

## Proof: rebuilding the OpenCode plugins

tack is proven when it rebuilds every OpenCode plugin in daily use, each one
built from a tack definition, with the same behaviour in OpenCode.

| Plugin                 | What it does                                     | tack needs                      |
| ---------------------- | ------------------------------------------------ | ------------------------------- |
| `sourcefed`            | delivers source events                           | a task, `EventBefore`           |
| `chauffeur`            | steers, adds skills, approves, benchmarks itself | `ToolAfter`, `Prompt`, commands |
| `todos`                | a todo tool, nudged if open                      | a tool, `Idle`                  |
| `codemode-only`        | routes tools via Code Mode                       | `ToolList`                      |
| `pdf-ocr`              | reads PDF text via `read`                        | `ToolList`                      |
| `ntfy-notify`          | pushes idles and questions                       | `Idle`, `Ask`, `Net`            |
| `openai-context-limit` | restores context limits                          | `Models`                        |
| `opencode-agents`      | spawns and messages peers                        | tools, session actions          |
| `opencode-artifacts`   | publishes Markdown pages                         | tools, `Net`                    |
| `opencode-history`     | searches earlier sessions                        | `Message`, `store`              |

Rebuilding them needs hooks beyond tool calls. Each is a hook in the core
registry, and each native plugin maps it to its harness's own event or says
it has none.

| Hook       | Fires when                                 | Verdicts       |
| ---------- | ------------------------------------------ | -------------- |
| `ToolList` | the harness builds the tools an agent sees | rewrite        |
| `Models`   | the harness builds its model catalog       | rewrite        |
| `Prompt`   | a user message is about to be sent         | allow, deny    |
| `Idle`     | a session finishes a turn                  | annotate       |
| `Ask`      | the harness asks the user a question       | allow, deny    |
| `Message`  | a user or agent message is complete        | none: observed |

`opencode-history` keeps its own store from the hooks every native plugin carries.
It handles `Message` for what was said and `ToolAfter` for what was done, and
writes each to a SQLite full-text index with the call's trace id. Its search
then covers every harness, and a hit links to the trace of that turn. The auth
plugins (`opencode-anthropic-auth`, `opencode-antigravity-auth`) and
`opencode-mobile-notifications` are third-party and outside the proof.

Each rebuilt plugin replaces its OpenCode entry in `opencode.jsonc` through
`<plugin> install opencode`, in the slice the Slices table names. [S9](https://github.com/wrkhse/tack/issues/188)
holds sourcefed's design and [S10](https://github.com/wrkhse/tack/issues/197) Chauffeur's. The proof
passes at the end of S10, when a week of daily use needs none of the
originals.

## Layout

```text
tack/
├─ crates/
│   ├─ tack/          the facade: re-exports, one feature per extension
│   ├─ core/          frame, verdict, hook registry, contracts
│   ├─ sdk/           what every plugin has
│   │   ├─ sdk/       plugin, Cx, commands; assembles the rest
│   │   ├─ cli/       incur, with mcp and skills as modules
│   │   ├─ telemetry/ spans and sinks
│   │   ├─ friction/  rules, the friction sink, friction_log
│   │   ├─ grants/    grants.toml, asks
│   │   ├─ config/    file layers, config files merged by key
│   │   └─ macros/    #[handler]: a doc comment as the tool's description
│   ├─ extensions/    one crate each: daemon, sandbox, store, ui, bench…
│   └─ bin/
│       ├─ build/     tack build and tack dev
│       └─ exec/      tack-exec, the sandbox binary
└─ fixtures/
    └─ filesystem/    the S1 proof plugin
```

Each folder is one crate, named `tack-<folder>`, and the grouping folders
(`sdk/`, `extensions/`, `bin/`) hold only crates. Crates enforce the one-way
dependencies below: they cannot form a cycle, and each sees only another's
public items. Plugin authors depend on `tack` alone and turn extensions on with
its features.

### Inside `sdk`

Each part of `sdk` is its own crate, or a module inside one, with one job and
a small interface. A part reaches another only through that interface and only
in the direction below, so changing one touches no other.

```mermaid
flowchart TB
    Plugin["plugin<br/>definition, Cx, tool!, hooks"]
    Commands["commands<br/>the Commands seam"]
    Cli["cli<br/>incur, global options"]
    Mcp["mcp<br/>stdio server"]
    Skills["skills<br/>skills add"]
    Grants["grants<br/>grants.toml, asks"]
    Config["config<br/>file layers, merge by key"]
    Telemetry["telemetry<br/>spans, sinks"]
    Friction["friction<br/>rules, friction sink, friction_log"]
    Cli --> Commands
    Mcp --> Plugin
    Skills --> Plugin
    Commands --> Plugin
    Grants --> Commands
    Plugin --> Config
    Telemetry --> Commands
    Friction --> Telemetry
    Friction --> Commands
```

| Module      | Owns                                              | Exposes to others                   |
| ----------- | ------------------------------------------------- | ----------------------------------- |
| `plugin`    | the definition, `Cx`, tools and hooks             | the plugin's tools and hooks        |
| `commands`  | the `Commands` seam every module adds commands to | `Commands`                          |
| `cli`       | incur, parsing, output formats, `--llms`          | nothing; the binary's entry         |
| `mcp`       | the stdio MCP server, every tool listed by name   | nothing; `--mcp`'s entry            |
| `skills`    | generating skills from tools                      | nothing; `skills add`               |
| `grants`    | `grants.toml`, asks and suggestions               | a read-only grant set               |
| `config`    | the file layers; config files merged by key       | merged files, for `cx.files()`      |
| `telemetry` | spans, the sinks and `telemetry.toml`             | `Sink` and the finished-span stream |
| `friction`  | rules, the `friction` sink and `friction_log`     | nothing; it reads span streams      |

- Only `tack-cli` depends on incur, so an incur upgrade touches one crate;
  `mcp` and `skills` are modules inside it that configure incur.
- `friction` sees spans only as telemetry's finished-span stream, and could
  be deleted without changing telemetry.
- Each module has its own tests through its interface, and a `README.md`.

`crates/` holds the core and the code that accepts modules and connections.
Each harness's native plugin is written by `install`, in `sdk`'s `cli`.

## Slices

Each slice ends in a behaviour that runs through its real boundary, proven
by rebuilding a plugin that needs exactly what the slice adds. Small plugins
land whole; Chauffeur starts in S6 and sourcefed in S7, and each is completed
in a slice of its own. Each issue holds its slice's design, steps and proof.

| Slice                                                                                     | Proof plugin                                 |
| ----------------------------------------------------------------------------------------- | -------------------------------------------- |
| [S1: filesystem over MCP, sandboxed](https://github.com/wrkhse/tack/issues/181)           | filesystem                                   |
| [S2: every native plugin carries every hook](https://github.com/wrkhse/tack/issues/182)   | codemode-only, openai-context-limit, pdf-ocr |
| [S3: telemetry in every plugin](https://github.com/wrkhse/tack/issues/183)                | todos                                        |
| [S4: plugin daemons, hooks across plugins](https://github.com/wrkhse/tack/issues/184)     | ntfy-notify, opencode-agents                 |
| [S5: store and secrets](https://github.com/wrkhse/tack/issues/185)                        | opencode-history, opencode-artifacts         |
| [S6: scripts, file layers and trust](https://github.com/wrkhse/tack/issues/186)           | Chauffeur's steering                         |
| [S7: the generated client](https://github.com/wrkhse/tack/issues/187)                     | sourcefed's monitors                         |
| [S8: ui, native in every harness](https://github.com/wrkhse/tack/issues/195)              | todos' panel, sourcefed's views              |
| [S9: sourcefed, rebuilt with full parity](https://github.com/wrkhse/tack/issues/188)      | sourcefed                                    |
| [S10: Chauffeur, rebuilt with full parity](https://github.com/wrkhse/tack/issues/197)     | Chauffeur, with bench                        |
| [S11: transports, remote, js, python, signing](https://github.com/wrkhse/tack/issues/189) |                                              |

[Workspaces](https://github.com/wrkhse/tack/issues/239) are a slice of their own, proposed after S4, whose daemons
they need, and before S10, whose bench forks each trial from one commit. S11 is
held until after S10.

## Verification

- Contract tests cover every verdict and framed exchange.
- Native plugin conformance runs the same call in each harness and checks
  the harness-native result.
- Each module builds and tests alone against the core, and a build of each
  row in the missing-module table checks its result.
- Sandbox tests prove an ungranted path, host or program is refused by the
  operating system. They start processes, so they run in CI only.
- A trace test follows one tool call through two plugins' daemons and checks
  every span shares one trace id.
- The filesystem, sourcefed and Chauffeur examples build and run end to end
  in CI.
- Each rebuilt OpenCode plugin passes its original plugin's tests, run
  against the tack build.

## Decided

| Choice              | Decision                                                         |
| ------------------- | ---------------------------------------------------------------- |
| Plugin definition   | a Rust value; scripts hold logic only                            |
| Tools               | `tool!(f)` on a `#[handler]`, named and described by `f`         |
| Context             | one `Cx` per call; module methods behind features                |
| Hooks               | `hook!(f)` values; `f`'s payload type names the hook             |
| Plugin hooks        | `<plugin>.<Hook>`, published with its schema; handled by name    |
| Needs               | capabilities taken as arguments; the user grants where           |
| Grants              | `~/.config/<plugin>/grants.toml`, written by the CLI             |
| CLI                 | each plugin's binary; tack's own CLI only builds                 |
| CLI pattern         | no arguments lists, arguments set, `--remove` undoes             |
| Daemons             | one per plugin that needs one, never shared                      |
| Telemetry           | always on; the plugin and user choose the sinks                  |
| Files               | `.files([folder])`: crate, user and trusted project layers       |
| Store backends      | OpenDAL, plus `libsql` and a JSONL log; SQLite by default        |
| Tool arguments      | `derive(Schema)`, re-exported from incur; paths are `tack::Path` |
| Refused file access | the OS refuses; `ReadFiles` returns the named deny `fs_denied`   |
| Worker network      | `nono`'s `proxy_only(port)`, to the egress proxy                 |
| Sandbox             | `nono` behind `Launcher`, in its own binary                      |
| Workspaces          | on by default, through LayerFS, in the `workspaces` plugin       |
| Extensions          | one `Extension` trait; modules inside sdk, extensions outside    |
| CLI framework       | incur, inside `sdk`; dependency approved                         |
| MCP                 | a connection from S1; every tool listed by name                  |
| Skills              | generated from tools by `skills add`, in `sdk`                   |
| Missing sandbox     | the build fails unless `sandbox().unsandboxed()`                 |
