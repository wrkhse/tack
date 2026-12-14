//! `cx.exec()` runs a program and returns its output, and names each
//! failure; `cx.fs().stat()` reads a file's size and change time.

#![cfg(test)]

use std::fs;

use tack_core::Deny;
use tack_plugin::{Cx, MAX_READ, Path};

fn run<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

#[test]
fn a_program_returns_its_output() {
    let exec = Cx::new().exec();

    assert_eq!(
        run(exec.run("/bin/echo", &["hi", "there"])),
        Ok("hi there\n".to_owned())
    );
    assert_eq!(
        run(exec.run("echo", &["on", "PATH"])),
        Ok("on PATH\n".to_owned())
    );
    // Its standard input is closed: `cat` ends at once.
    assert_eq!(run(exec.run("/bin/cat", &[])), Ok(String::new()));
}

#[test]
fn a_failing_or_missing_program_is_a_named_deny() {
    let exec = Cx::new().exec();
    let limit = (MAX_READ + 1).to_string();

    let failed = run(exec.run("/bin/sh", &["-c", "echo bad >&2; exit 3"]));
    let missing = run(exec.run("/no/such/program", &[]));
    let flood = run(exec.run("/usr/bin/head", &["-c", &limit, "/dev/zero"]));
    let binary = run(exec.run("/usr/bin/printf", &["\\377"]));

    assert_eq!(
        failed,
        Err(Deny::ExecFailed {
            program: "/bin/sh".to_owned(),
            reason: "exit status: 3: bad".to_owned(),
        })
    );
    assert!(
        matches!(&missing, Err(Deny::ExecFailed { program, .. }) if program == "/no/such/program"),
        "{missing:?}"
    );
    assert_eq!(missing.map_err(|deny| deny.code()), Err("exec_failed"));
    assert_eq!(
        flood,
        Err(Deny::ExecFailed {
            program: "/usr/bin/head".to_owned(),
            reason: format!("output larger than {MAX_READ} bytes"),
        })
    );
    assert_eq!(
        binary,
        Err(Deny::ExecFailed {
            program: "/usr/bin/printf".to_owned(),
            reason: "output not UTF-8 text".to_owned(),
        })
    );
}

#[test]
fn the_end_of_a_long_error_output_is_kept() {
    let failed = run(Cx::new().exec().run(
        "/bin/sh",
        &["-c", "printf 'x%.0s' $(seq 1 3000); printf END >&2; exit 1"],
    ));
    let long = run(Cx::new().exec().run(
        "/bin/sh",
        &[
            "-c",
            "head -c 5000 /dev/zero | tr '\\0' a >&2; printf END >&2; exit 1",
        ],
    ));

    assert_eq!(
        failed.map_err(|deny| deny.to_string()),
        Err("exec_failed /bin/sh: exit status: 1: END".to_owned())
    );
    let Err(Deny::ExecFailed { reason, .. }) = long else {
        panic!("{long:?}");
    };
    assert!(reason.ends_with("aEND"), "{reason}");
    assert_eq!(reason.len(), "exit status: 1: ".len() + 2000);
}

#[test]
fn stat_gives_size_change_time_and_type() {
    let dir = std::env::temp_dir().join(format!("tack-stat-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("scratch");
    fs::write(dir.join("f"), "hello").expect("file");
    let fs_ = Cx::new().fs();

    let file = run(fs_.stat(&Path::from(dir.join("f")))).expect("stat");
    let folder = run(fs_.stat(&Path::from(dir.clone()))).expect("stat");
    let missing = run(fs_.stat(&Path::from(dir.join("missing"))));
    fs::remove_dir_all(&dir).expect("clean up");

    assert_eq!((file.size, file.is_file), (5, true));
    assert!(file.modified_ms > 1_700_000_000_000);
    assert!(!folder.is_file);
    assert_eq!(missing.map_err(|deny| deny.code()), Err("fs_failed"));
}

#[test]
fn an_exec_deny_names_its_cause() {
    let denied = Deny::exec(
        "ocr",
        &std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    );
    let other = Deny::exec("ocr", &std::io::Error::other("boom"));

    assert_eq!(denied.to_string(), "exec_denied ocr");
    assert_eq!(denied.code(), "exec_denied");
    assert_eq!(other.to_string(), "exec_failed ocr: boom");
}

#[test]
fn output_of_exactly_max_read_bytes_is_returned() {
    let limit = MAX_READ.to_string();

    let full = run(Cx::new()
        .exec()
        .run("/usr/bin/head", &["-c", &limit, "/dev/zero"]));

    assert_eq!(
        full.map(|text| u64::try_from(text.len()).ok()),
        Ok(Some(MAX_READ))
    );
}
