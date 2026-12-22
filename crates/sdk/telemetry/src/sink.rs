use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use tack_core::SecretName;

use crate::Span;

/// Somewhere a plugin's spans go beside its log.
///
/// Spans reach a sink from the log, in a process of their own, so a slow or
/// failing sink never delays a call. A batch that fails is sent again after
/// the plugin's next call, so a sink can see a span twice.
pub trait Sink: Send + Sync {
    /// What `telemetry` lists it as, and what its progress is kept under:
    /// distinct among the plugin's sinks, and the same each run.
    fn name(&self) -> String;

    /// The host it sends spans to, if they leave this machine's files. The
    /// user must have granted it, or the sink is given nothing.
    fn host(&self) -> Option<String> {
        None
    }

    /// The secret it sends with its spans. The user must have granted it, or
    /// the sink is given nothing. Only tack's own sinks can read its value.
    fn secret(&self) -> Option<SecretName> {
        None
    }

    /// Takes `spans`, oldest first.
    ///
    /// # Errors
    ///
    /// Why none of them, or not all, were taken.
    fn send(&self, spans: &[Span]) -> Result<(), SinkError>;
}

/// Why a sink, or the choice of sinks, was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SinkError {
    code: &'static str,
    reason: String,
}

impl SinkError {
    /// The error named `code`, explained by `reason`.
    #[must_use]
    pub fn new(code: &'static str, reason: impl fmt::Display) -> Self {
        Self {
            code,
            reason: reason.to_string(),
        }
    }

    /// The stable name of the error.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        self.code
    }
}

impl fmt::Display for SinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code, self.reason)
    }
}

impl std::error::Error for SinkError {}

/// Appends each span to the file at `path` as one line of JSON. The path is
/// absolute or starts with `~/`, and its folder must exist.
#[must_use]
pub fn file(path: impl Into<PathBuf>) -> Box<dyn Sink> {
    Box::new(File { path: path.into() })
}

struct File {
    path: PathBuf,
}

impl Sink for File {
    fn name(&self) -> String {
        format!("file {}", self.path.display())
    }

    fn send(&self, spans: &[Span]) -> Result<(), SinkError> {
        let path = expanded(&self.path)?;
        let failed = |error: &dyn fmt::Display| {
            SinkError::new("sink_io", format!("{}: {error}", path.display()))
        };
        let mut lines = Vec::new();
        for span in spans {
            serde_json::to_writer(&mut lines, span).map_err(|error| failed(&error))?;
            lines.push(b'\n');
        }

        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut file| file.write_all(&lines))
            .map_err(|error| failed(&error))
    }
}

/// `path` with a leading `~` expanded to the user's home.
///
/// # Errors
///
/// `sink_path` when it is still not absolute.
pub fn expanded(path: &Path) -> Result<PathBuf, SinkError> {
    let full = match (path.strip_prefix("~"), std::env::var_os("HOME")) {
        (Ok(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => path.to_owned(),
    };
    if full.is_absolute() {
        Ok(full)
    } else {
        Err(SinkError::new(
            "sink_path",
            format!("{}: not absolute, nor under ~/", path.display()),
        ))
    }
}
