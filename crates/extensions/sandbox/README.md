# tack_sandbox

The sandbox a worker runs in: folder grants become a [nono](https://docs.rs/nono/0.82.0)
capability set, applied by `tack-exec` (`crates/bin/exec`) before it executes the worker.

```mermaid
flowchart LR
    P["Policy<br/>read, write, network, executable"] --> L["Launcher::command"]
    L -->|"tack-exec &lt;policy-json&gt; &lt;worker&gt; args"| E["tack-exec<br/>Sandbox::apply_auto"]
    E -->|"exec"| W["worker"]
    W -->|"EPERM / EACCES"| D["FsDenied<br/>fs_denied &lt;path&gt;"]
```

| Module        | What it holds                                                                                            |
| ------------- | -------------------------------------------------------------------------------------------------------- |
| `policy.rs`   | `Grants` (`read`, `write`), `Network` (`Blocked` or `ProxyOnly(port)`), `Policy` and `to_capability_set` |
| `launcher.rs` | `Launcher`: checks a policy and builds the `tack-exec` command                                           |
| `deny.rs`     | `FsDenied`: a refused file access, named `fs_denied <path>`                                              |
| `loader.rs`   | Linux only: the ELF dynamic loader and multiarch library folders a dynamically linked worker needs       |

- A write grant is read and write; a read grant is read only.
- Every path must be absolute and exist; nono canonicalizes it.
- The worker may execute only `Policy::executable`; `tack-exec` refuses any other program.
- `ProxyOnly` on a Linux kernel without Landlock network rules (ABI v4) is refused by `tack-exec`: the seccomp fallback needs a supervisor an exec'd worker does not have.

```rust
use tack_sandbox::{FsDenied, Grants, Launcher, Network, Policy};

let policy = Policy {
    grants: Grants { read: vec!["/home/me/reference".into()], write: vec!["/home/me/work".into()] },
    network: Network::Blocked,
    executable: "/usr/local/bin/filesystem-worker".into(),
};
let child = Launcher::new("/usr/local/bin/tack-exec").command(&policy, ["--serve"])?.spawn()?;

// In the worker:
let path = std::path::Path::new("/home/me/reference/notes.md");
if let Err(error) = std::fs::write(path, "hi") {
    if let Some(deny) = FsDenied::from_io(path, &error) {
        eprintln!("{deny}"); // fs_denied /home/me/reference/notes.md
    }
}
```

The proof is `crates/bin/exec/tests/sandbox.rs`: a worker under `tack-exec` writes a granted
folder, and is refused an ungranted write, an ungranted read and a TCP connect, each beside a
control run outside the sandbox.
