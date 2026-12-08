//! The five tools beside `write_file`, each run in the sandboxed worker over
//! `--mcp` and the CLI, with the reference server's arguments.

#![cfg(test)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Scratch, all, session};
use serde_json::{Value, json};

/// `work` granted for writing, `reference` for reading, `other` not at all.
struct Folders {
    scratch: Scratch,
    work: PathBuf,
    reference: PathBuf,
    other: PathBuf,
}

impl Folders {
    fn new(name: &str) -> Self {
        let scratch = Scratch::new(name);
        let folder = |name: &str| {
            let path = scratch.0.join(name);
            fs::create_dir_all(&path).expect("folder");
            path.canonicalize().expect("canonical")
        };
        let (work, reference, other) = (folder("work"), folder("reference"), folder("other"));
        scratch.grant(&[
            "--write".as_ref(),
            work.as_os_str(),
            "--read".as_ref(),
            reference.as_os_str(),
        ]);
        fs::write(work.join("notes.md"), "alpha\nbeta\ngamma\n").expect("notes");
        fs::create_dir_all(work.join("sub")).expect("sub");
        fs::write(work.join("sub/deep.md"), "deep").expect("deep");
        fs::write(work.join("sub/skip.txt"), "skip").expect("skip");
        fs::write(reference.join("ref.md"), "ref").expect("ref");
        fs::write(other.join("secret.md"), "secret").expect("secret");
        Self {
            scratch,
            work,
            reference,
            other,
        }
    }

    /// Calls `tool` over `--mcp`: its text, unquoted, and whether it failed.
    fn call(&self, tool: &str, arguments: &Value) -> (String, bool) {
        let responses = session(
            &self.scratch,
            &[
                json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                    "name": tool, "arguments": arguments,
                }}),
            ],
        );
        let result = &responses[1]["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        let text = serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_owned());
        (text, result["isError"] == true)
    }

    fn cli(&self, args: &[&str]) -> (String, bool) {
        let out = self.scratch.filesystem().args(args).output().expect("run");
        (all(&out), out.status.success())
    }
}

fn s(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

#[test]
fn read_text_file_reads_whole_head_and_tail() {
    let f = Folders::new("read");
    let notes = f.work.join("notes.md");

    assert_eq!(
        f.call("read_text_file", &json!({"path": notes})),
        ("alpha\nbeta\ngamma\n".to_owned(), false)
    );
    assert_eq!(
        f.call("read_text_file", &json!({"path": notes, "head": 2})),
        ("alpha\nbeta".to_owned(), false)
    );
    assert_eq!(
        f.call("read_text_file", &json!({"path": notes, "tail": 1})),
        ("gamma".to_owned(), false)
    );
    assert_eq!(
        f.call(
            "read_text_file",
            &json!({"path": notes, "head": 1, "tail": 1})
        ),
        (
            "invalid_args head and tail cannot both be given".to_owned(),
            true
        )
    );
    let (text, ok) = f.cli(&["read-text-file", "--path", s(&notes), "--head", "1"]);
    assert!(ok && text.trim() == "alpha", "{text}");
}

#[test]
fn reads_outside_the_grants_are_refused_by_the_os() {
    let f = Folders::new("read-denied");
    let secret = f.other.join("secret.md");

    assert_eq!(
        f.call("read_text_file", &json!({"path": secret})),
        (format!("fs_denied {}", secret.display()), true)
    );
    assert_eq!(
        f.call("list_directory", &json!({"path": f.other})),
        (format!("fs_denied {}", f.other.display()), true)
    );
    assert_eq!(
        f.call(
            "read_text_file",
            &json!({"path": f.reference.join("ref.md")})
        ),
        ("ref".to_owned(), false)
    );
}

#[test]
fn list_directory_marks_folders_and_files() {
    let f = Folders::new("list");

    assert_eq!(
        f.call("list_directory", &json!({"path": f.work})),
        ("[FILE] notes.md\n[DIR] sub".to_owned(), false)
    );
    let (text, ok) = f.cli(&["list-directory", "--path", s(&f.work)]);
    assert!(ok && text.contains("[DIR] sub"), "{text}");
}

#[test]
fn search_files_matches_relative_globs_and_excludes() {
    let f = Folders::new("search");
    let path = |p: &str| f.work.join(p).display().to_string();

    assert_eq!(
        f.call("search_files", &json!({"path": f.work, "pattern": "*.md"})),
        (path("notes.md"), false)
    );
    assert_eq!(
        f.call(
            "search_files",
            &json!({"path": f.work, "pattern": "**/*.md"})
        ),
        (
            format!("{}\n{}", path("notes.md"), path("sub/deep.md")),
            false
        )
    );
    assert_eq!(
        f.call(
            "search_files",
            &json!({"path": f.work, "pattern": "**/*.md", "excludePatterns": ["sub"]})
        ),
        (path("notes.md"), false)
    );
    let (none, failed) = f.call("search_files", &json!({"path": f.work, "pattern": "*.rs"}));
    assert!(
        !failed && none.starts_with("No matches found for pattern '*.rs' under "),
        "{none}"
    );
    let (text, ok) = f.cli(&[
        "search-files",
        "--path",
        s(&f.work),
        "--pattern",
        "**/*.txt",
        "--exclude-patterns",
        "*.md",
    ]);
    assert!(ok && text.trim() == path("sub/skip.txt"), "{text}");
}

#[test]
fn edit_file_applies_edits_in_order_and_dry_run_writes_nothing() {
    let f = Folders::new("edit");
    let notes = f.work.join("notes.md");
    let edits = json!([{"oldText": "beta", "newText": "BETA"}, {"oldText": "BETA\ngamma", "newText": "done"}]);

    let (diff, failed) = f.call(
        "edit_file",
        &json!({"path": notes, "edits": edits, "dryRun": true}),
    );
    assert!(!failed && diff.contains("-beta\n-gamma\n+done"), "{diff}");
    assert_eq!(
        fs::read_to_string(&notes).expect("notes"),
        "alpha\nbeta\ngamma\n"
    );

    let (_, failed) = f.call("edit_file", &json!({"path": notes, "edits": edits}));
    assert!(!failed);
    assert_eq!(fs::read_to_string(&notes).expect("notes"), "alpha\ndone\n");

    let (missed, failed) = f.call(
        "edit_file",
        &json!({"path": notes, "edits": [
            {"oldText": "alpha", "newText": "A"}, {"oldText": "nowhere", "newText": "x"},
        ]}),
    );
    assert!(
        failed && missed.starts_with("invalid_args no match for oldText:"),
        "{missed}"
    );
    assert_eq!(
        fs::read_to_string(&notes).expect("all or none"),
        "alpha\ndone\n"
    );
}

#[test]
fn writes_outside_the_write_grant_are_refused_by_the_os() {
    let f = Folders::new("write-denied");
    let read_only = f.reference.join("ref.md");
    let made = f.other.join("made");

    assert_eq!(
        f.call(
            "edit_file",
            &json!({"path": read_only, "edits": [{"oldText": "ref", "newText": "x"}]})
        ),
        (format!("fs_denied {}", read_only.display()), true)
    );
    assert_eq!(fs::read_to_string(&read_only).expect("ref"), "ref");
    assert_eq!(
        f.call("create_directory", &json!({"path": made})),
        (format!("fs_denied {}", made.display()), true)
    );
    assert!(!made.exists());
}

#[test]
fn create_directory_makes_parents_and_accepts_an_existing_folder() {
    let f = Folders::new("mkdir");
    let deep = f.work.join("a/b/c");
    let expected = (
        format!("Successfully created directory {}", deep.display()),
        false,
    );

    assert_eq!(f.call("create_directory", &json!({"path": deep})), expected);
    assert_eq!(f.call("create_directory", &json!({"path": deep})), expected);
    assert!(deep.is_dir());
    let (text, ok) = f.cli(&["create-directory", "--path", s(&f.work.join("cli"))]);
    assert!(ok && f.work.join("cli").is_dir(), "{text}");
}
