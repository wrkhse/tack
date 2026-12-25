//! `ReadFiles` and `WriteFiles` read, list and create through the operating system, and name
//! each failure.

#![cfg(test)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use tack_core::Deny;
use tack_plugin::{Capability, Entry, Kind, MAX_READ, Path, ReadFiles, WriteFiles};

/// A scratch folder, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("tack-fs-{name}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("scratch");
        Self(dir)
    }

    fn path(&self, name: &str) -> Path {
        Path::from(self.0.join(name))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn failed(path: &Path, reason: &str) -> Deny {
    Deny::FsFailed {
        path: path.to_string(),
        reason: reason.to_owned(),
    }
}

#[test]
fn read_returns_text_up_to_the_limit() {
    let scratch = Scratch::new("read");
    let limit = usize::try_from(MAX_READ).expect("limit");
    let (small, exact, over, binary) = (
        scratch.path("small"),
        scratch.path("exact"),
        scratch.path("over"),
        scratch.path("binary"),
    );
    fs::write(small.as_std(), "hi").expect("small");
    fs::write(exact.as_std(), "a".repeat(limit)).expect("exact");
    fs::write(over.as_std(), "a".repeat(limit + 1)).expect("over");
    fs::write(binary.as_std(), [0xff, 0xfe]).expect("binary");
    let fs = ReadFiles::given();

    assert_eq!(MAX_READ, 8 * 1024 * 1024);
    assert_eq!(run(fs.read_to_string(&small)), Ok("hi".to_owned()));
    assert_eq!(
        run(fs.read_to_string(&exact)).map(|text| text.len()),
        Ok(limit)
    );
    assert_eq!(
        run(fs.read_to_string(&over)),
        Err(failed(&over, &format!("larger than {MAX_READ} bytes")))
    );
    assert_eq!(
        run(fs.read_to_string(&binary)),
        Err(failed(&binary, "not UTF-8 text"))
    );
    assert!(matches!(
        run(fs.read_to_string(&scratch.path("missing"))),
        Err(Deny::FsFailed { .. })
    ));
}

#[test]
fn list_sorts_entries_and_never_follows_a_link() {
    let scratch = Scratch::new("list");
    fs::create_dir(scratch.0.join("b-dir")).expect("dir");
    fs::write(scratch.0.join("a-file"), "").expect("file");
    symlink(scratch.0.join("b-dir"), scratch.0.join("c-link")).expect("link");
    let entry = |name: &str, kind| Entry {
        name: name.to_owned(),
        kind,
    };

    let entries = run(ReadFiles::given().list(&Path::from(scratch.0.clone())));

    assert_eq!(
        entries,
        Ok(vec![
            entry("a-file", Kind::File),
            entry("b-dir", Kind::Dir),
            entry("c-link", Kind::Other),
        ])
    );
    assert!(matches!(
        run(ReadFiles::given().list(&scratch.path("a-file"))),
        Err(Deny::FsFailed { .. })
    ));
}

#[test]
fn create_dir_makes_parents_accepts_an_existing_folder_and_names_a_failure() {
    let scratch = Scratch::new("mkdir");
    let deep = scratch.path("a/b/c");
    fs::write(scratch.0.join("file"), "").expect("file");
    let under_file = scratch.path("file/sub");
    let fs = WriteFiles::given();

    assert_eq!(run(fs.create_dir(&deep)), Ok(()));
    assert_eq!(run(fs.create_dir(&deep)), Ok(()));
    assert!(deep.as_std().is_dir());
    assert!(matches!(
        run(fs.create_dir(&under_file)),
        Err(Deny::FsFailed { path, .. }) if path == under_file.to_string()
    ));
}

#[test]
fn join_names_a_child() {
    assert_eq!(
        Path::from(PathBuf::from("/w")).join("a.md").to_string(),
        "/w/a.md"
    );
}
