//! How long one call of a tool or hook may run before its worker is killed.

use std::time::Duration;

/// A call's limit when its tool or hook declares none.
pub const DEFAULT_LIMIT: Duration = Duration::from_secs(60);

/// The longest limit a tool or hook may declare, in seconds: ten minutes.
pub const MAX_LIMIT_SECS: u64 = 600;

/// `SECS` as a limit. Outside 1 to `MAX_LIMIT_SECS` the plugin does not
/// build: the compiler names `call_limit_out_of_range`.
pub const fn checked<const SECS: u64>() -> Duration {
    const {
        assert!(
            SECS >= 1 && SECS <= MAX_LIMIT_SECS,
            "call_limit_out_of_range: a call limit is 1 to 600 seconds"
        );
    }
    Duration::from_secs(SECS)
}
