//! `#[handler]` on a real function: it stays callable, and its doc comment is
//! its `DESCRIPTION`.

use tack_plugin_macros::handler;

/// Says hi,
///
///   to everyone
#[handler]
const fn hi() -> &'static str {
    "hi"
}

#[test]
fn the_function_stays_and_its_doc_comment_is_the_description() {
    assert_eq!(hi(), "hi");
    assert_eq!(hi::DESCRIPTION, "Says hi, to everyone");
}
