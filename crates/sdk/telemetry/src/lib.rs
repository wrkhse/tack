//! What a plugin did: one span per tool call and hook run, kept in the
//! plugin's state folder, read back by its `logs` command and sent on to the
//! sinks the plugin or its user chose.
//!
//! A span names what ran, how long it took and how it ended. It holds no
//! argument, result, message or path.

mod choice;
#[cfg(feature = "d1")]
mod d1;
mod export;
#[cfg(any(feature = "d1", feature = "otlp"))]
mod http;
#[cfg(any(feature = "d1", feature = "otlp"))]
mod keychain;
mod log;
#[cfg(feature = "otlp")]
mod otlp;
mod sink;
mod span;
#[cfg(feature = "sqlite")]
mod sqlite;
#[cfg(any(feature = "d1", feature = "sqlite"))]
mod table;
#[cfg(test)]
mod testing;
mod trace;

pub use choice::{By, Choice, Named, Sinks};
#[cfg(feature = "d1")]
pub use d1::d1;
pub use export::{Exporter, Status};
pub use log::{MAX_SPANS, SpanLog, state_dir};
#[cfg(feature = "otlp")]
pub use otlp::{axiom, otlp, otlp_with};
pub use sink::{Sink, SinkError, file};
pub use span::{Kind, MAX_NAME, Outcome, Running, Span, What};
#[cfg(feature = "sqlite")]
pub use sqlite::sqlite;
pub use trace::{Id, Trace};
