//! Where a plugin is harder to use than it should be: rules that match its
//! finished spans, reports in someone's own words, and the entries both leave in
//! its state folder.
//!
//! It only records. Nothing here blocks, slows or changes a call.

mod entry;
mod log;
mod report;
mod rule;
#[cfg(test)]
mod testing;

pub use entry::{Entry, Seen, Severity};
pub use log::{FrictionLog, MAX_ENTRIES};
pub use report::{REPORTED, Report};
pub use rule::{Rule, Rules};
