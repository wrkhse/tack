# Friction

Where a plugin is harder to use than it should be. Rules match its tool calls
and hook runs as they finish, and each match is counted in an entry that
`<plugin> friction` lists. It only records: no call is blocked or changed.

| Module     | Holds                                                                   |
| ---------- | ----------------------------------------------------------------------- |
| `rule.rs`  | `Rule` and `Rules`: which finished spans are friction                   |
| `entry.rs` | `Entry`: one friction, in [frog](https://github.com/wevm/frog)'s format |
| `log.rs`   | `FrictionLog`: the entries in the plugin's state folder                 |

Every plugin has these rules:

```rust,ignore
// At once: a crash, a timeout, a sandbox refusal, or a code tack does not know.
Rule::plugin_faults()
// At once: arguments that do not fit the tool's schema.
Rule::rejected_arguments()
// A hook denied for the same reason 3 times in one session.
Rule::recurring_denies(3)
// The same call 5 times in one session, among its last 20 calls.
Rule::repeated_calls(5)
```

A plugin replaces one by giving its own, and adds others:

```rust,ignore
plugin("chauffeur").friction([
    Rule::repeated_calls(5).except("monitor_status"),
    Rule::when("slow-search", |span| span.name == "search" && span.duration_us > 5_000_000),
])
```

```bash
chauffeur friction
chauffeur friction 20261207101500-repeated-calls
chauffeur friction 20261207101500-repeated-calls --remove
```

- **One entry, counted:** the same rule, version, tool and code is one entry.
  A new version of the plugin starts a new one.
- **Until removed:** an entry stays until `--remove`, even when a newer version
  no longer matches. At most 200 are kept; past that, new ones are dropped.
- **No content:** an entry holds names, codes, times and a count. Repeats are
  found with the span log's marks, so it never holds an argument.
- **A session is needed** to count repeats, so calls from the command line are
  never repeats.
- **Where:** `friction/<id>/friction.md` beside the spans, readable by this
  user alone, never in the project being worked on.
- **Best effort:** a match that cannot be written within about 50 ms is
  dropped, and the call goes on.
