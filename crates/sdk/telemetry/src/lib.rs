//! What a plugin did: one span per tool call and hook run, kept in the
//! plugin's state folder, read back by its `logs` command and sent on to the
//! sinks the plugin or its user chose.
//!
//! A span names what ran, how long it took and how it ended. It holds no
//! argument, result, message or path.

mod choice;
mod export;
mod log;
mod sink;
mod span;
#[cfg(test)]
mod testing;
mod trace;

pub use choice::{By, Choice, Sinks};
pub use export::{Exporter, Status};
pub use log::{MAX_SPANS, SpanLog, state_dir};
pub use sink::{Sink, SinkError, file};
pub use span::{Kind, MAX_NAME, Outcome, Running, Span, What};
pub use trace::{Id, Trace};
