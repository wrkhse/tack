//! The daemon proof plugin: a task that beats into a granted folder.

use std::path::PathBuf;
use std::time::Duration;

use tack::daemon::daemon;
use tack::sandbox::sandbox;
use tack::{Cx, Deny, Need, Path, Plugin, plugin};

/// The environment variable naming the folder the task beats into.
pub const FOLDER: &str = "HEARTBEAT_FOLDER";

/// How often it beats.
pub const EVERY: Duration = Duration::from_millis(200);

/// The heartbeat plugin's definition.
#[must_use]
pub fn definition() -> Plugin {
    plugin("heartbeat")
        .version(env!("CARGO_PKG_VERSION"))
        .describe("Beats into a folder while its daemon runs")
        .register(daemon().task(beat).needs([Need::FsWrite]))
        .register(sandbox())
}

async fn beat(cx: Cx) -> Result<(), Deny> {
    let folder = std::env::var(FOLDER).map_err(|error| Deny::Invalid {
        reason: format!("{FOLDER}: {error}"),
    })?;
    beat_into(&cx, &Path::from(PathBuf::from(folder))).await
}

/// Counts beats in `beats` until cancelled, then writes `stopped`. The word
/// in `orders` ends it sooner: `fail`, `panic` or `finish`, carried out once.
///
/// # Errors
///
/// The deny for a file it cannot write, for `fail`, and `Cancelled`.
///
/// # Panics
///
/// When told to `panic`.
#[allow(clippy::panic, reason = "a panicking task is what the fixture proves")]
pub async fn beat_into(cx: &Cx, folder: &Path) -> Result<(), Deny> {
    let orders = folder.join("orders");
    for beat in 1_u64.. {
        cx.fs()
            .write(&folder.join("beats"), &beat.to_string())
            .await?;
        let order = cx.fs().read_to_string(&orders).await.unwrap_or_default();
        if !order.is_empty() {
            cx.fs().write(&orders, "").await?;
        }
        match order.trim() {
            "fail" => {
                return Err(Deny::Invalid {
                    reason: "told to fail".to_owned(),
                });
            }
            "panic" => panic!("told to panic"),
            "finish" => return Ok(()),
            _ => {}
        }
        if let Err(cancelled) = cx.sleep(EVERY).await {
            cx.fs().write(&folder.join("stopped"), "").await?;
            return Err(cancelled);
        }
    }
    Ok(())
}
