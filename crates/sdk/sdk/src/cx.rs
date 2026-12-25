use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use tack_core::Deny;
use tack_plugin_telemetry::{OpenStep, Steps};
use tokio::io::AsyncReadExt;

use crate::Path;
use crate::time::{Stop, Timer};

/// The largest file `Fs::read_to_string` returns, in bytes: a reply must fit in one
/// worker message.
pub const MAX_READ: u64 = 8 * 1024 * 1024;

/// The most entries `Fs::list` returns for one folder.
pub const MAX_ENTRIES: usize = 100_000;

/// The context a tool runs with: the only way it reaches the outside world.
#[derive(Clone, Debug, Default)]
pub struct Cx {
    call: Call,
    steps: Option<Steps>,
    timer: Timer,
    deadline: Option<Instant>,
    stop: Option<Stop>,
}

impl Cx {
    /// A context for one call.
    #[must_use]
    pub const fn new() -> Self {
        Self::of(Call { project: None })
    }

    /// A context for `call`.
    #[must_use]
    pub const fn of(call: Call) -> Self {
        Self {
            call,
            steps: None,
            timer: Timer::System,
            deadline: None,
            stop: None,
        }
    }

    /// The context, keeping each `span` in `steps`. Without this, none is
    /// kept.
    #[must_use]
    pub fn keeping(self, steps: &Steps) -> Self {
        Self {
            steps: Some(steps.clone()),
            ..self
        }
    }

    /// The context, with `limit` left before its deadline.
    #[must_use]
    pub fn within(self, limit: Duration) -> Self {
        Self {
            deadline: self.timer.instant().checked_add(limit),
            ..self
        }
    }

    /// The context, cancelled once `stop` is asked for.
    #[must_use]
    pub fn stopped_by(self, stop: &Stop) -> Self {
        Self {
            stop: Some(stop.clone()),
            ..self
        }
    }

    /// The context, on `timer`'s time.
    pub(crate) fn timed_by(self, timer: Timer) -> Self {
        Self { timer, ..self }
    }

    /// The time. A test's clock starts at the Unix epoch.
    #[must_use]
    pub fn now(&self) -> SystemTime {
        self.timer.now()
    }

    /// How long the run has before its deadline, past which it has failed.
    /// `None` for a task, which has no deadline.
    #[must_use]
    pub fn time_left(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(self.timer.instant()))
    }

    /// Whether the run should end: its deadline passed, or its daemon is
    /// stopping.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.time_left() == Some(Duration::ZERO) || self.stop.as_ref().is_some_and(Stop::asked)
    }

    /// Returns once `is_cancelled`. A run then has a moment to finish before
    /// its worker is killed.
    pub async fn cancelled(&self) {
        let stopped = async {
            match &self.stop {
                Some(stop) => stop.wait().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = stopped => {}
            () = self.timer.sleep_until(self.deadline) => {}
        }
    }

    /// Waits for `time`: `cx.sleep(MINUTE).await?` in a loop ends a task
    /// when it is cancelled.
    ///
    /// # Errors
    ///
    /// `Cancelled`, as soon as the run is cancelled.
    pub async fn sleep(&self, time: Duration) -> Result<(), Deny> {
        let until = self.timer.instant().checked_add(time);
        tokio::select! {
            biased;
            () = self.cancelled() => Err(Deny::Cancelled),
            () = self.timer.sleep_until(until) => Ok(()),
        }
    }

    /// What the call is part of.
    #[must_use]
    pub const fn call(&self) -> &Call {
        &self.call
    }

    /// Times a step of this call, such as one request, until what this returns
    /// is dropped: `let _ocr = cx.span("ocr");`. It is a child span in the
    /// call's trace. A call that is killed keeps none.
    ///
    /// `cx.span("ocr").end(result)` ends it with a `Result`, which it returns:
    /// a deny makes it a failed step.
    ///
    /// It holds only its name, times and a deny's code. `cx.span("poll").content(text)` adds
    /// `text`, which goes to every sink.
    pub fn span(&self, name: &str) -> OpenStep {
        OpenStep::new(name, self.steps.clone())
    }

    /// File access. Refusals come back as named denies.
    #[must_use]
    pub const fn fs(&self) -> Fs {
        Fs { _private: () }
    }

    /// Running granted programs. Refusals come back as named denies.
    #[must_use]
    pub const fn exec(&self) -> Exec {
        Exec { _private: () }
    }
}

/// What a call is part of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// The folder the session works in, or a command was run in. It needs no
    /// grant to be named: the sandbox keeps a worker from asking the operating
    /// system for it. `None` when it cannot be read or is not UTF-8.
    pub project: Option<PathBuf>,
}

/// A file's size and when it last changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// Its size, in bytes.
    pub size: u64,
    /// When it last changed, in milliseconds since the Unix epoch.
    pub modified_ms: u128,
    /// Whether it is a regular file.
    pub is_file: bool,
}

/// Program runs whose failures are named denies: `Deny::ExecDenied` when
/// the operating system refuses the program, and `Deny::ExecFailed` for any
/// other failure, a non-zero exit included.
#[derive(Clone, Copy, Debug)]
pub struct Exec {
    _private: (),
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

/// What a folder entry is. A symbolic link is `Other`: it is never followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A folder.
    Dir,
    /// A regular file.
    File,
    /// Anything else, symbolic links included.
    Other,
}

/// One entry of a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The entry's name inside its folder.
    pub name: String,
    /// What the entry is.
    pub kind: Kind,
}

/// File operations whose failures are named denies.
///
/// Each failure is `Deny::FsDenied` when the operating system refuses
/// access, and `Deny::FsFailed` for any other failure.
#[derive(Clone, Copy, Debug)]
pub struct Fs {
    _private: (),
}

impl Fs {
    /// Creates or overwrites the file at `path` with `content`.
    ///
    /// # Errors
    ///
    /// The deny for the failure.
    pub async fn write(self, path: &Path, content: &str) -> Result<(), Deny> {
        tokio::fs::write(path.as_std(), content)
            .await
            .map_err(|error| Deny::fs(path, &error))
    }

    /// The file at `path` as UTF-8 text, at most `MAX_READ` bytes.
    ///
    /// # Errors
    ///
    /// The deny for the failure; `FsFailed` for a larger or non-UTF-8 file.
    pub async fn read_to_string(self, path: &Path) -> Result<String, Deny> {
        let file = tokio::fs::File::open(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        let mut bytes = Vec::new();
        file.take(MAX_READ + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_READ) {
            return Err(failed(path, format!("larger than {MAX_READ} bytes")));
        }

        String::from_utf8(bytes).map_err(|_| failed(path, "not UTF-8 text".to_owned()))
    }

    /// The size, change time and type of the file at `path`, following
    /// symbolic links.
    ///
    /// # Errors
    ///
    /// The deny for the failure.
    pub async fn stat(self, path: &Path) -> Result<Stat, Deny> {
        let meta = tokio::fs::metadata(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_millis());
        Ok(Stat {
            size: meta.len(),
            modified_ms,
            is_file: meta.is_file(),
        })
    }

    /// The entries of the folder at `path`, sorted by name, at most
    /// `MAX_ENTRIES`. Names that are not UTF-8 are converted lossily.
    ///
    /// # Errors
    ///
    /// The deny for the failure, also when an entry's type cannot be read;
    /// `FsFailed` past `MAX_ENTRIES`.
    pub async fn list(self, path: &Path) -> Result<Vec<Entry>, Deny> {
        let mut dir = tokio::fs::read_dir(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))?;
        let mut entries = Vec::new();
        while let Some(entry) = dir
            .next_entry()
            .await
            .map_err(|error| Deny::fs(path, &error))?
        {
            if entries.len() == MAX_ENTRIES {
                return Err(failed(path, format!("more than {MAX_ENTRIES} entries")));
            }
            let kind = entry
                .file_type()
                .await
                .map_err(|error| Deny::fs(path.join(entry.file_name()), &error))?;
            let kind = if kind.is_dir() {
                Kind::Dir
            } else if kind.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            entries.push(Entry {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind,
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));

        Ok(entries)
    }

    /// Creates the folder at `path` and any missing parents. An existing
    /// folder succeeds.
    ///
    /// # Errors
    ///
    /// The deny for the failure.
    pub async fn create_dir(self, path: &Path) -> Result<(), Deny> {
        tokio::fs::create_dir_all(path.as_std())
            .await
            .map_err(|error| Deny::fs(path, &error))
    }
}

fn failed(path: &Path, reason: String) -> Deny {
    Deny::FsFailed {
        path: path.to_string(),
        reason,
    }
}
