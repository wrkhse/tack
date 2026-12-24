//! Sends logged spans to the plugin's sinks from a process of its own, and
//! `telemetry`, the command that lists and chooses the sinks.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command as Process, Stdio};
use std::sync::Arc;

use incur::{Command, Context, Schema};
use serde::{Deserialize, Serialize};
use tack_plugin_grants::GrantsFile;
use tack_plugin_telemetry::{
    By, Choice, Exporter, Marker, Marks, Named, Sink, SinkError, Sinks, Span, SpanLog, Status,
};

/// The argument that starts the plugin binary to send its logged spans.
pub const EXPORT_FLAG: &str = "--tack-export";

/// Keeps spans: each in the log, and from there in the sinks.
#[derive(Clone)]
pub struct Outlet {
    log: SpanLog,
    sinks: Sinks,
    file: GrantsFile,
}

impl Outlet {
    /// Keeps spans in `log` and `own`, the plugin's sinks, unless the user
    /// chose others beside the grants in `file`.
    pub fn new(log: SpanLog, own: Vec<Box<dyn Sink>>, file: GrantsFile) -> Self {
        let sinks = Sinks::new(own, file.folder().to_owned());
        Self { log, sinks, file }
    }

    /// Logs `span` with its `marks` and then its `steps`, and starts an export
    /// of them unless one is about to run or there is nowhere to send them.
    pub fn keep(&self, span: &Span, marks: &Marks, steps: &[Span]) {
        self.log.append_marked(span, marks);
        let session = Marks {
            session: marks.session.clone(),
            ..Marks::default()
        };
        for step in steps {
            self.log.append_marked(step, &session);
        }
        let sends = self
            .sinks
            .chosen()
            .is_ok_and(|(_, sinks)| !sinks.is_empty());
        if sends && Exporter::new(self.log.clone()).needed() {
            let _ = start();
        }
    }

    /// Makes the marks of the spans it keeps.
    pub fn marker(&self) -> Option<Marker> {
        self.log.marker()
    }

    /// Sends what is logged and not yet sent: the export process's work.
    pub fn export(&self) -> io::Result<()> {
        Exporter::new(self.log.clone()).run(|| {
            self.sinks
                .chosen()
                .map_or_default(|(_, sinks)| sinks)
                .into_iter()
                .map(|sink| match self.denied(sink.as_ref()) {
                    Some(error) => Arc::new(Denied {
                        name: sink.name(),
                        error,
                    }),
                    None => sink,
                })
                .collect()
        })
    }

    /// Why `sink` may not send, when the user has not granted its host or its
    /// secret.
    fn denied(&self, sink: &dyn Sink) -> Option<SinkError> {
        let (host, secret) = (sink.host(), sink.secret());
        if host.is_none() && secret.is_none() {
            return None;
        }
        // Grants that cannot be read grant nothing.
        let grants = self.file.load().unwrap_or_default();
        if let Some(host) = host.filter(|host| !grants.hosts().contains(host)) {
            return Some(SinkError::new(
                "net_denied",
                format!("{host}: allow it with grant --host {host}"),
            ));
        }
        let secret = secret.filter(|secret| !grants.secrets().contains(secret))?;
        let name = secret.as_str();
        Some(SinkError::new(
            "secret_denied",
            format!("{name}: allow it with grant --secret {name}"),
        ))
    }
}

/// Stands in for a sink that may not send.
struct Denied {
    name: String,
    error: SinkError,
}

impl Sink for Denied {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn send(&self, _: &[Span]) -> Result<(), SinkError> {
        Err(self.error.clone())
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
    /// A SQLite database to keep spans in; repeat for more.
    sqlite: Option<Vec<String>>,
    /// The URL of an OpenTelemetry collector to send spans to; repeat for
    /// more. Its host must be granted with grant --host.
    otlp: Option<Vec<String>>,
    /// The name of the secret that holds the token of the --otlp collectors.
    /// It must be granted with grant --secret.
    secret: Option<String>,
    /// An Axiom dataset to send spans to, with the token from the axiom secret;
    /// repeat for more.
    axiom: Option<Vec<String>>,
    /// A Cloudflare D1 database to keep spans in, as its account's id, a slash
    /// and its own id, with the token from the cloudflare secret; repeat for
    /// more.
    d1: Option<Vec<String>>,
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

/// `telemetry` lists the sinks; `--file`, `--sqlite`, `--otlp`, `--axiom` and
/// `--d1` add one first, in place of the plugin's own.
pub fn command(outlet: Outlet) -> Command {
    Command::new()
        .description(
            "List where the plugin's spans go beside its log; --file, --sqlite, --otlp, --axiom and --d1 add one, --remove takes it away, --off leaves only the log",
        )
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                choose(&outlet.sinks, c.options)
                    .and_then(|()| rows(&outlet))
                    .map_err(|error| incur::Error::new(error.code(), error.to_string()))
            },
        )
}

fn choose(sinks: &Sinks, options: Options) -> Result<(), SinkError> {
    let given = Choice::of(Named {
        file: options.file.unwrap_or_default(),
        sqlite: options.sqlite.unwrap_or_default(),
        otlp: options.otlp.unwrap_or_default(),
        secret: options.secret,
        axiom: options.axiom.unwrap_or_default(),
        d1: options.d1.unwrap_or_default(),
    })?;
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
            let name = sink.name();
            let mut status = exporter
                .status(&name)
                .map_err(|error| SinkError::new("logs_unreadable", error))?;
            if let Some(error) = outlet.denied(sink.as_ref()) {
                status.failed = Some(error.to_string());
            }
            Ok(Row {
                state: state(status),
                sink: name,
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
