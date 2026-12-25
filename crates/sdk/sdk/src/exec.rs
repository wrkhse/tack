use tack_core::{Deny, Need};

use crate::{Capability, MAX_READ};

/// Running the programs the user granted.
///
/// Each failure is `Deny::ExecDenied` when the operating system refuses the
/// program, and `Deny::ExecFailed` for any other failure, a non-zero exit
/// included.
#[derive(Clone, Copy, Debug)]
pub struct Exec {
    _private: (),
}

impl Capability for Exec {
    const NEED: Need = Need::Exec;

    fn given() -> Self {
        Self { _private: () }
    }
}

impl Exec {
    /// Runs `program` with `args`, its standard input closed, and returns
    /// its standard output as UTF-8 text, at most `MAX_READ` bytes. A
    /// program named without a `/` is found on `PATH`.
    ///
    /// # Errors
    ///
    /// The deny for the failure; `ExecFailed` with the exit status and the
    /// end of its error output for a non-zero exit, and for output past
    /// `MAX_READ` bytes or not UTF-8.
    pub async fn run(self, program: &str, args: &[&str]) -> Result<String, Deny> {
        let output = tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|error| Deny::exec(program, &error))?;
        let exec_failed = |reason: String| Deny::ExecFailed {
            program: program.to_owned(),
            reason,
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let tail: String = stderr.chars().rev().take(STDERR_TAIL).collect();
            let tail: String = tail.chars().rev().collect();
            return Err(exec_failed(format!("{}: {}", output.status, tail.trim())));
        }
        if u64::try_from(output.stdout.len()).map_or(true, |len| len > MAX_READ) {
            return Err(exec_failed(format!("output larger than {MAX_READ} bytes")));
        }
        String::from_utf8(output.stdout)
            .map_err(|_| exec_failed("output not UTF-8 text".to_owned()))
    }
}

/// How much of a failed program's error output its deny keeps, in
/// characters.
const STDERR_TAIL: usize = 2000;
