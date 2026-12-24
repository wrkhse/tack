# todos

A todo list for each project, and a reminder of what is still open: the
`todo_write` tool replaces the list, and the `Idle` hook names its open items
when the agent stops, once for each list. A changed list is progress, and is
named again.

A list is a file in `$XDG_DATA_HOME/todos` named by its project's folder, so
sessions in the same project share it. The user grants that folder, which must
exist first. Until then the agent is not offered the tool, and the hook does
not run.

```bash
tack build fixtures/todos --target mcp --out dist
mkdir -p ~/.local/share/todos
dist/todos grant --write ~/.local/share/todos
dist/todos install opencode
```

tack passes on one nudge for each user message, which stands in for the
original's limit on reminders in a row and its delay before one.

`src/list.rs` and `src/remind.rs` hold the original's tests; `tests/reminder.rs`
runs the built plugin in its sandbox, with no grant for the project itself.
