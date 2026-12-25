# heartbeat

The daemon proof plugin: its task counts beats in a granted folder until its
daemon stops.

```bash
tack build fixtures/heartbeat --target mcp --out dist
dist/heartbeat grant --write ~/beats
HEARTBEAT_FOLDER=~/beats dist/heartbeat daemon
echo fail > ~/beats/orders   # or panic, or finish
```

`tests/daemon.rs` runs the built binary, and `tests/beat.rs` runs the task
alone on a `TestClock`.
