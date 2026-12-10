//! The built pdf-ocr answers `OpenCode`'s `ToolAfter` for a PDF `read` in its
//! sandboxed worker: it runs the granted `indra-ocr`, caches the text, and
//! does nothing until the user grants what it needs.

#![cfg(test)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir()
            .join(format!(
                "tack-pdf-ocr-{name}-{}-{nanos}",
                std::process::id()
            ))
            .canonicalize_or_create();
        for folder in ["home", "docs", "cache", "bin", "config/pdf-ocr", "state"] {
            fs::create_dir_all(dir.join(folder)).expect("scratch");
        }
        fs::write(dir.join("docs/doc.pdf"), "%PDF-1.4\nfake").expect("pdf");
        let ocr = dir.join("bin/indra-ocr");
        fs::write(
            &ocr,
            "#!/bin/bash\necho \"# OCR of $1\" >> \"$XDG_CACHE_HOME/calls\"\necho \"# OCR text\"\n",
        )
        .expect("ocr");
        fs::set_permissions(&ocr, fs::Permissions::from_mode(0o755)).expect("chmod");
        Self(dir)
    }

    fn grant(&self) {
        let toml = format!(
            "read = [{docs:?}]\nwrite = [{cache:?}]\nexec = [{ocr:?}, \"/bin/bash\"]\n",
            docs = self.0.join("docs"),
            cache = self.0.join("cache"),
            ocr = self.0.join("bin/indra-ocr"),
        );
        let file = self.0.join("config/pdf-ocr/grants.toml");
        fs::write(&file, toml).expect("grants");
        fs::set_permissions(
            self.0.join("config/pdf-ocr"),
            fs::Permissions::from_mode(0o700),
        )
        .expect("chmod");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
    }

    /// `pdf-ocr --tack-hook opencode` for a `read` of `file`.
    fn read(&self, file: &str) -> Value {
        tack_exec();
        let event = json!({
            "hook": "ToolAfter",
            "payload": {
                "tool": "read",
                "input": { "filePath": file },
                "result": { "output": "OUT", "content": [{ "type": "text", "text": "orig" }] },
            },
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_pdf-ocr"))
            .args(["--tack-hook", "opencode"])
            .current_dir(self.0.join("docs"))
            .env("HOME", self.0.join("home"))
            .env("XDG_CONFIG_HOME", self.0.join("config"))
            .env("XDG_STATE_HOME", self.0.join("state"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.0.join("bin").display()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start pdf-ocr");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(event.to_string().as_bytes())
            .expect("write the event");
        let out = child.wait_with_output().expect("pdf-ocr output");
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).expect("a verdict")
    }

    fn log(&self) -> String {
        fs::read_to_string(self.0.join("state/pdf-ocr/hooks.log")).unwrap_or_default()
    }
}

trait CanonicalOrCreate {
    fn canonicalize_or_create(self) -> PathBuf;
}

impl CanonicalOrCreate for PathBuf {
    fn canonicalize_or_create(self) -> PathBuf {
        fs::create_dir_all(&self).expect("scratch");
        self.canonicalize().expect("canonical")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Puts a current `tack-exec` beside `pdf-ocr`, once per test process.
fn tack_exec() {
    static BUILT: OnceLock<()> = OnceLock::new();

    BUILT.get_or_init(|| {
        let binary = PathBuf::from(env!("CARGO_BIN_EXE_pdf-ocr"));
        let profile = binary.parent().expect("profile folder");
        let target = profile
            .parent()
            .expect("target folder")
            .join("tack-exec-for-pdf-ocr");
        let name = profile.file_name().expect("profile name");
        let cargo_profile = if name == "debug" {
            "dev".as_ref()
        } else {
            name
        };
        let out = Command::new(env!("CARGO"))
            .args(["build", "--quiet", "-p", "tack-exec", "--profile"])
            .arg(cargo_profile)
            .arg("--target-dir")
            .arg(&target)
            .output()
            .expect("run cargo build");
        assert!(out.status.success(), "building tack-exec: {out:?}");

        let staged = profile.join(format!(".tack-exec-po-{}", std::process::id()));
        fs::copy(target.join(name).join("tack-exec"), &staged).expect("copy tack-exec");
        fs::rename(&staged, profile.join("tack-exec")).expect("move tack-exec into place");
    });
}

#[test]
fn a_granted_pdf_read_gets_its_ocr_text_then_the_cached_text() {
    let scratch = Scratch::new("granted");
    scratch.grant();

    let first = scratch.read("doc.pdf");
    let second = scratch.read("doc.pdf");
    let calls = fs::read_to_string(scratch.0.join("cache/calls")).unwrap_or_default();

    assert_eq!(first["verdict"], "rewrite", "{first}");
    let result = &first["payload"]["result"];
    assert_eq!(
        result["content"][0],
        json!({ "type": "text", "text": "# OCR text\n" })
    );
    assert_eq!(
        result["content"][1],
        json!({ "type": "text", "text": "orig" })
    );
    assert_eq!(
        result["output"],
        json!({ "value": "OUT", "ocr": "# OCR text\n" })
    );
    assert_eq!(result["metadata"]["ocr"]["cached"], false);
    assert_eq!(
        second["payload"]["result"]["metadata"]["ocr"]["cached"],
        true
    );
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(calls.contains("docs/doc.pdf"), "{calls}");
}

#[test]
fn a_read_that_is_not_a_pdf_is_left_alone() {
    let scratch = Scratch::new("text");
    scratch.grant();

    assert_eq!(scratch.read("notes.txt"), json!({ "verdict": "allow" }));
}

#[test]
fn without_its_grants_the_hook_does_not_run_and_says_why() {
    let scratch = Scratch::new("ungranted");

    let verdict = scratch.read("doc.pdf");

    assert_eq!(verdict, json!({ "verdict": "allow" }));
    assert!(
        scratch
            .log()
            .ends_with(" opencode ToolAfter read [read] not granted: FsRead, FsWrite, Exec\n"),
        "{}",
        scratch.log()
    );
    assert!(!scratch.0.join("cache/calls").exists());
}
