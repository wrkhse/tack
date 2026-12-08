# tack_sandbox

The sandbox a worker runs in: folder grants become a [nono](https://docs.rs/nono/0.82.0)
capability set, applied by `tack-exec` (`crates/bin/exec`) before it executes the worker.

A plugin registers it with `.register(sandbox())`: `Sandbox` is the plugin SDK's
`Isolation`, so each tool call runs in a worker under `tack-exec` with the plugin's
grants, no network, and the plugin binary as the only executable.

```mermaid
flowchart LR
    S["sandbox()<br/>Isolation::command"] -->|"grants.toml → Policy"| P
    P["Policy<br/>read, write, network, executable"] --> L["Launcher::command"]
    L -->|"tack-exec &lt;policy-json&gt; &lt;worker&gt; args"| E["tack-exec<br/>Sandbox::apply_auto"]
    E -->|"exec"| W["worker"]
    W -->|"EPERM / EACCES"| D["tack_core::Deny::fs<br/>fs_denied &lt;path&gt;"]
```

| Module         | What it holds                                                                                                    |
| -------------- | ---------------------------------------------------------------------------------------------------------------- |
| `policy.rs`    | `tack_core::Grants` as the folders, `Network` (`Blocked` or `ProxyOnly(port)`), `Policy` and `to_capability_set` |
| `extension.rs` | `sandbox()`, `Sandbox` (the core's `Isolation`) and `beside`, which finds `tack-exec`                            |
| `launcher.rs`  | `Launcher`: checks a policy and builds the `tack-exec` command                                                   |
| `loader.rs`    | Linux only: the ELF dynamic loader and multiarch library folders a dynamically linked worker needs               |

- A write grant is read and write; a read grant is read only.
- Every path must be absolute and exist; nono canonicalizes it. On macOS a grant under
  `/private/var`, `/private/tmp` or `/private/etc` is given to nono as `/var/…`, `/tmp/…`
  or `/etc/…`, so Seatbelt allows both spellings: `$TMPDIR` is `/var/folders/…`.
- `tack-exec` is found beside the plugin binary and nowhere else: `PATH` is not
  searched, so the program that applies the sandbox is the one installed with the
  plugin. Without it a call fails with `tack_exec_missing`. `tack build` uses the
  same `beside` lookup for `tack`.
- The crate depends on `tack_core` and nono alone, never on an SDK crate: a plugin
  registers `sandbox()` through the core's `Isolation` contract.
- The worker may execute only `Policy::executable`; `tack-exec` refuses any other program.
- `ProxyOnly` on a Linux kernel without Landlock network rules (ABI v4) is refused by `tack-exec`: the seccomp fallback needs a supervisor an exec'd worker does not have.

```rust
use tack_core::Deny;
use tack_core::Grants;
use tack_sandbox::{Launcher, Network, Policy};

let policy = Policy {
    grants: Grants::new(["/home/me/reference".into()].into(), ["/home/me/work".into()].into())?,
    network: Network::Blocked,
    executable: "/usr/local/bin/filesystem-worker".into(),
};
let child = Launcher::new("/usr/local/bin/tack-exec").command(&policy, ["--serve"])?.spawn()?;

// In the worker:
let path = std::path::Path::new("/home/me/reference/notes.md");
if let Err(error) = std::fs::write(path, "hi") {
    eprintln!("{}", Deny::fs(path.display(), &error)); // fs_denied /home/me/reference/notes.md
}
```

The proof is `crates/bin/exec/tests/sandbox.rs`: a worker under `tack-exec` writes a granted
folder, and is refused an ungranted write, an ungranted read and a TCP connect, each beside a
control run outside the sandbox. Through a plugin, `fixtures/filesystem/tests/sandbox.rs` runs
the built `filesystem`: a granted write succeeds, and a write to a folder the user can write
but did not grant is refused with `fs_denied` over the CLI and `--mcp`.
