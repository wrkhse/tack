//! `openai-context-limit --tack-check` checks the definition, as `tack build` runs it,
//! and names the harnesses that have no `Models` event.

#![cfg(test)]

use std::process::Command;

#[test]
fn the_check_names_the_harnesses_without_models() {
    let out = Command::new(env!("CARGO_BIN_EXE_openai-context-limit"))
        .arg(tack::CHECK_FLAG)
        .output()
        .expect("run openai-context-limit");

    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "missing-hook openai-context-limit: hook Models has no event in claude, codex, pi\n"
    );
}
