//! The names a refusal carries and the text content holds.

use tack_core::{Content, Deny};

#[test]
fn a_refusal_is_named_by_its_code() {
    let denied = Deny::FsDenied {
        path: "/work/a.md".to_owned(),
    };
    let failed = Deny::FsFailed {
        path: "/work/b.md".to_owned(),
        reason: "No such file or directory".to_owned(),
    };

    assert_eq!(denied.code(), "fs_denied");
    assert_eq!(denied.to_string(), "fs_denied /work/a.md");
    assert_eq!(failed.code(), "fs_failed");
    assert_eq!(
        failed.to_string(),
        "fs_failed /work/b.md: No such file or directory"
    );
}

#[test]
fn an_invalid_call_is_named_invalid_args() {
    let invalid = Deny::Invalid {
        reason: "head and tail cannot both be given".to_owned(),
    };

    assert_eq!(invalid.code(), "invalid_args");
    assert_eq!(
        invalid.to_string(),
        "invalid_args head and tail cannot both be given"
    );
}

#[test]
fn a_refused_access_is_fs_denied_with_its_path() {
    let eperm = std::io::Error::from_raw_os_error(1);
    let eacces = std::io::Error::from_raw_os_error(13);

    for error in [eperm, eacces] {
        assert_eq!(
            Deny::fs("/reference/notes.md", &error).to_string(),
            "fs_denied /reference/notes.md"
        );
    }
}

#[test]
fn any_other_failure_is_fs_failed_with_its_reason() {
    let missing = std::io::Error::new(std::io::ErrorKind::NotFound, "gone");

    assert_eq!(
        Deny::fs("/work/a.md", &missing),
        Deny::FsFailed {
            path: "/work/a.md".to_owned(),
            reason: "gone".to_owned(),
        }
    );
}

#[test]
fn text_content_keeps_its_text() {
    assert_eq!(
        Content::text("wrote /work/a.md").as_text(),
        "wrote /work/a.md"
    );
}
