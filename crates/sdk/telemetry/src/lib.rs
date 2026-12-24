//! What a plugin did: one span per tool call, hook run and step, kept in the
//! plugin's state folder, read back by its `logs` command and sent on to the
//! sinks the plugin or its user chose.
//!
//! A span names what ran, how long it took and how it ended, and
//! which friction rules it matched. It holds no argument, result, message or
//! path, unless the plugin gives a step content. The log alone also keeps a run's
//! `Marks`, which tell whether two runs were the same.

mod choice;
#[cfg(feature = "d1")]
mod d1;
mod export;
#[cfg(any(feature = "d1", feature = "otlp"))]
mod http;
#[cfg(any(feature = "d1", feature = "otlp"))]
mod keychain;
mod log;
mod mark;
#[cfg(feature = "otlp")]
mod otlp;
mod sink;
mod span;
#[cfg(feature = "sqlite")]
mod sqlite;
mod step;
#[cfg(any(feature = "d1", feature = "sqlite"))]
mod table;
#[cfg(test)]
mod testing;
mod trace;

pub use choice::{By, Choice, Named, Sinks};
#[cfg(feature = "d1")]
pub use d1::d1;
pub use export::{Exporter, Status};
pub use log::{MAX_SPANS, Marked, SpanLog, state_dir};
pub use mark::{Mark, Marker, Marks};
#[cfg(feature = "otlp")]
pub use otlp::{axiom, otlp, otlp_with};
pub use sink::{Sink, SinkError, file};
pub use span::{Kind, MAX_NAME, Outcome, Running, Span, What};
#[cfg(feature = "sqlite")]
pub use sqlite::sqlite;
pub use step::{MAX_CONTENT, MAX_STEPS, OpenStep, Step, Steps};
pub use trace::{Id, Trace};
