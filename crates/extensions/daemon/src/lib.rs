//! `daemon()`: the long-running tasks of a plugin, and the command that runs
//! them.

mod extension;
mod restart;
mod supervisor;

pub use extension::{Daemon, daemon};
