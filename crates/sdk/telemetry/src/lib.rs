//! What a plugin did: one span per tool call and hook run, kept in the
//! plugin's state folder and read back by its `logs` command.
//!
//! A span names what ran, how long it took and how it ended. It holds no
//! argument, result, message or path.

mod log;
mod span;
mod trace;

pub use log::{MAX_SPANS, SpanLog, state_dir};
pub use span::{Kind, MAX_NAME, Outcome, Running, Span, What};
pub use trace::{Id, Trace};
