# tack_plugin_daemon

The daemon a plugin registers for its long-running tasks:

```rust,ignore
async fn poll(cx: Cx) -> Result<(), Deny> {
    loop {
        check(&cx).await?;
        cx.sleep(MINUTE).await?;
    }
}

plugin("sourcefed")
    .register(daemon().task(poll).needs([Need::FsWrite]))
    .register(sandbox())
```

```bash
sourcefed daemon
```

```text
task poll started
task poll failed, starts again in 1s: fs_denied /w/state.json
task poll started
```

```mermaid
flowchart LR
    U["sourcefed daemon"] --> S["supervisor<br/>unsandboxed"]
    G["grants.toml"] -->|"read at each start"| S
    S -->|"Isolation::command<br/>one worker per task"| W["worker<br/>task with Cx"]
    W -->|"error, panic or exit"| S
    S -->|"closes its input to stop it"| W
```

| Module          | What it holds                                                 |
| --------------- | ------------------------------------------------------------- |
| `extension.rs`  | `daemon()`, `.task`, `.needs` and the `daemon` command        |
| `supervisor.rs` | keeps each task running until it ends, gives up or is stopped |
| `restart.rs`    | how long to wait after a failure, and when to give up         |

- The daemon does not start until the user has granted what its tasks need.
- A task that returns `Ok` is done. One that fails or panics starts again after
  1 s, then twice as long each time up to 5 minutes. A run of 10 minutes starts
  the waits over.
- The fifth failure within 10 minutes ends the task. The others keep running,
  and the daemon exits with `daemon_failed` once they have ended.
- On Ctrl-C or `SIGTERM`, `cx.sleep` returns `Cancelled` and each task has 5 s
  to finish. A daemon that is killed closes its workers' input, so its tasks
  stop the same way.

The proof is `fixtures/heartbeat`: its tests run the built binary and make its
task fail, panic, finish, stop and lose its daemon.
