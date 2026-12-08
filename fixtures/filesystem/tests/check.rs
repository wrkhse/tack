//! `filesystem --tack-check` checks the definition and exits, as
//! `tack build` runs it: silent and successful for a sound plugin.

#![cfg(test)]

mod common;

use common::{Scratch, all};

#[test]
fn a_sound_definition_checks_silently() {
    let scratch = Scratch::new("check");

    let out = scratch
        .filesystem()
        .arg(tack::CHECK_FLAG)
        .output()
        .expect("run filesystem");

    assert!(out.status.success(), "{}", all(&out));
    assert_eq!(all(&out), "");
    assert!(!scratch.grants_toml().exists());
}
