//! Sends logged spans to the plugin's sinks from a process of its own, and
//! `telemetry`, the command that lists and chooses the sinks.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command as Process, Stdio};

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_plugin_telemetry::{By, Choice, Exporter, SinkError, Sinks, Span, SpanLog, Status};

/// The argument that starts the plugin binary to send its logged spans.
pub const EXPORT_FLAG: &str = "--tack-export";

/// Keeps spans: each in the log, and from there in the sinks.
#[derive(Clone)]
pub struct Outlet {
    log: SpanLog,
    sinks: Sinks,
}

impl Outlet {
    pub const fn new(log: SpanLog, sinks: Sinks) -> Self {
        Self { log, sinks }
    }

    /// Logs `span`, and starts an export of it unless one is about to run or
    /// there is nowhere to send it.
    pub fn keep(&self, span: &Span) {
        self.log.append(span);
        let sends = self
            .sinks
            .chosen()
            .is_ok_and(|(_, sinks)| !sinks.is_empty());
        if sends && Exporter::new(self.log.clone()).needed() {
            let _ = start();
        }
    }

    /// Sends what is logged and not yet sent: the export process's work.
    pub fn export(&self) -> io::Result<()> {
        Exporter::new(self.log.clone())
            .run(|| self.sinks.chosen().map_or_default(|(_, sinks)| sinks))
    }
}

/// Starts the export process. It leaves the call's process group and folder,
/// so it outlives the call and holds neither open.
fn start() -> io::Result<()> {
    let mut export = Process::new(std::env::current_exe()?)
        .arg(EXPORT_FLAG)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    // A server outlives its exports, and must collect each one.
    std::thread::Builder::new().spawn(move || export.wait())?;
    Ok(())
}

/// The arguments of `telemetry`.
#[derive(Deserialize, Schema)]
struct Options {
    /// A file to append spans to, as JSON lines; repeat for more.
    file: Option<Vec<String>>,
    /// Take away the given sinks; with none given, go back to the plugin's
    /// own.
    #[serde(default)]
    remove: bool,
    /// Keep spans in the log only.
    #[serde(default)]
    off: bool,
}

/// One sink, as `telemetry` lists it.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    sink: String,
    chosen_by: &'static str,
    state: String,
}

/// `telemetry` lists the sinks; `--file` adds one first, in place of the
/// plugin's own.
pub fn command(outlet: Outlet) -> Command {
    Command::new()
        .description(
            "List where the plugin's spans go beside its log; --file adds a file, --remove takes it away, --off leaves only the log",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                choose(&outlet.sinks, &c.options)
                    .and_then(|()| rows(&outlet))
                    .map_err(|error| incur::Error::new(error.code(), error.to_string()))
            },
        )
}

fn choose(sinks: &Sinks, options: &Options) -> Result<(), SinkError> {
    let given = Choice::of(options.file.as_deref().unwrap_or_default())?;
    match (options.off, options.remove, given.is_empty()) {
        (false, false, true) => Ok(()),
        (false, false, false) => sinks.add(given),
        (false, true, false) => sinks.take(&given),
        (false, true, true) => sinks.reset(),
        (true, false, true) => sinks.off(),
        (true, ..) => Err(SinkError::new(
            "invalid_args",
            "--off goes with no other option",
        )),
    }
}

fn rows(outlet: &Outlet) -> Result<Vec<Row>, SinkError> {
    let (by, sinks) = outlet.sinks.chosen()?;
    let chosen_by = match by {
        By::Plugin => "plugin",
        By::User => "user",
    };
    let exporter = Exporter::new(outlet.log.clone());
    sinks
        .iter()
        .map(|sink| {
            let sink = sink.name();
            let status = exporter
                .status(&sink)
                .map_err(|error| SinkError::new("logs_unreadable", error))?;
            Ok(Row {
                state: state(status),
                sink,
                chosen_by,
            })
        })
        .collect()
}

fn state(status: Status) -> String {
    match status {
        Status {
            failed: Some(failed),
            waiting,
        } => format!("{failed}; {waiting} waiting"),
        Status { waiting: 0, .. } => "ok".to_owned(),
        Status { waiting, .. } => format!("{waiting} waiting"),
    }
}
