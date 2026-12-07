//! Declares a tack plugin: its tools, what each needs, and the context a
//! tool runs with.

mod cx;
mod path;
mod plugin;
mod tool;

pub use cx::{Cx, Fs};
pub use path::Path;
pub use plugin::{BuildError, Plugin, plugin};
pub use tool::Tool;
