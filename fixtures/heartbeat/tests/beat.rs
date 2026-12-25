//! The task alone, on a clock the test controls.

#![cfg(test)]

use std::path::PathBuf;
use std::time::Duration;

use tack::testing::TestClock;
use tack::{Capability, Deny, Path, WriteFiles};

#[test]
fn a_minute_of_beats_takes_no_minute_and_a_cancel_ends_it() {
    let folder = std::env::temp_dir().join(format!("tack-beat-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
    let clock = TestClock::new();
    let cx = clock.cx();
    let into = Path::from(PathBuf::from(&folder));
    let minute = Duration::from_mins(1);

    let (running, beats, ended) = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime")
        .block_on(async {
            let mut task = Box::pin(heartbeat::beat_into(&cx, WriteFiles::given(), &into));
            let running = clock.run(&mut task, minute).await;
            let beats = read("beats");
            clock.cancel();
            (running, beats, clock.run(&mut task, Duration::ZERO).await)
        });
    let stopped = read("stopped");
    std::fs::remove_dir_all(&folder).expect("remove the folder");

    assert_eq!(running, None);
    // One at the start, then five a second.
    assert_eq!(beats.as_deref(), Some("301"));
    assert_eq!(ended, Some(Err(Deny::Cancelled)));
    assert_eq!(stopped.as_deref(), Some(""));
}
