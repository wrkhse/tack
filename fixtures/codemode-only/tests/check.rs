//! `codemode-only --tack-check` checks the definition, as `tack build` runs it,
//! and names the harnesses that have no `ToolList` event.

#![cfg(test)]

use std::process::Command;

#[test]
fn the_check_names_the_harnesses_without_toollist() {
    let out = Command::new(env!("CARGO_BIN_EXE_codemode-only"))
        .arg(tack::CHECK_FLAG)
        .output()
        .expect("run codemode-only");

    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "missing-hook codemode-only: hook ToolList has no event in claude, codex, pi\n"
    );
}
