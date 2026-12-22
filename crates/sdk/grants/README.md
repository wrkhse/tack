# Grants

The folders, programs, hosts and secrets a user granted a plugin, kept in its config folder and written by
its `grant` command. The CLI serves only the tools these grants allow, and the
sandbox (`crates/extensions/sandbox`) confines the worker to them.

| Module      | Holds                                                                            |
| ----------- | -------------------------------------------------------------------------------- |
| `grants.rs` | `give` and `take`: resolve `~` and symlinks, add or remove folders               |
| `file.rs`   | `GrantsFile`: where `grants.toml` is, `load` with hostile checks, `give`, `take` |
| `error.rs`  | `GrantError`, each with a stable name such as `grant_symlink`                    |

```mermaid
flowchart LR
    U["filesystem grant --write ~/work"] -->|"resolve: ~, absolute, no .., real folder"| F["~/.config/filesystem/grants.toml<br/>0600 in a 0700 folder"]
    F -->|"load: no symlink, owner, mode, 1 MiB"| G["Grants"]
    G -->|"allows(needs)"| C["CLI and --mcp: granted tools"]
    G -->|"read(), write()"| S["sandbox policy"]
```

```rust,ignore
let file = GrantsFile::locate("filesystem", |key| std::env::var_os(key))?;
let grants = file.give(&[], &["~/work".to_owned()])?;

assert!(grants.allows(&[Need::FsWrite]));
for folder in grants.write() { /* read-write in the sandbox */ }
```

```toml
# ~/.config/filesystem/grants.toml
read = ["/Users/me/reference"]
write = ["/Users/me/work"]
```

- **Where:** `$XDG_CONFIG_HOME/<plugin>/grants.toml` when that is absolute,
  else `$HOME/.config/<plugin>/grants.toml`. The plugin's name must be plain
  (`[A-Za-z0-9_-]`).
- **Reading** follows `crates/daemon`'s grants rules: the folder and the file
  belong to this user and are not writable by group or other (`grant_owner`);
  the file is opened once without following a final symlink or blocking on a
  FIFO, and must be a regular file (`grant_symlink`); at most 1 MiB
  (`grant_limit`); TOML with only `read` and `write` (`grant_parse`). A
  missing folder or file grants nothing.
- **One type:** `Grants` lives in `tack_core` with its folder rules and
  `allows(needs)`; the sandbox's policy carries the same value.
- **Folders** are absolute with no `.` or `..` (`grant_relative`,
  `grant_parent`), at most 4096 bytes, and 64 per list. `give` expands a
  leading `~`, resolves symlinks, and requires an existing folder
  (`grant_missing`, `grant_not_folder`).
- **Removing:** `grant --write ~/work --remove` takes away what the same
  arguments gave. A folder that no longer exists is matched as written.
- **Writing** creates the folder `0700`, writes `0600` beside the file and
  renames over it, so a reader never sees half a file.
- **Takes effect** when the plugin next starts: tools are chosen as it loads.
