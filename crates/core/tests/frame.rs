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
fn text_content_keeps_its_text() {
    assert_eq!(
        Content::text("wrote /work/a.md").as_text(),
        "wrote /work/a.md"
    );
}
