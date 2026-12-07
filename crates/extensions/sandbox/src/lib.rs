//! The sandbox a worker runs in.
//!
//! A [`Policy`] names the folders a worker may read and write, its network
//! and its executable. [`Launcher`] checks the policy and builds the command
//! that starts the worker under `tack-exec`, which applies the policy with
//! [nono] (Seatbelt on macOS, Landlock on Linux) and then executes the worker.
//! A refused file access reaches the worker as `PermissionDenied`, which
//! `tack_core::Deny::fs` names `fs_denied <path>`.

#[cfg(feature = "plugin")]
mod extension;
mod launcher;
#[cfg(target_os = "linux")]
mod loader;
mod policy;

#[cfg(feature = "plugin")]
pub use extension::{Sandbox, TACK_EXEC, locate, sandbox};
pub use launcher::{LaunchError, Launcher};
pub use policy::{Grants, Network, Policy, PolicyError};
