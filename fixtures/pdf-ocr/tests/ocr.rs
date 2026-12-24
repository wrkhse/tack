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
        // As `grant` makes it, whatever the umask.
        fs::set_permissions(
            dir.join("config/pdf-ocr"),
            fs::Permissions::from_mode(0o700),
        )
        .expect("chmod");
        fs::write(dir.join("docs/doc.pdf"), "%PDF-1.4\nfake").expect("pdf");
        let scratch = Self(dir);
        scratch.ocr("echo \"# OCR text\"");
        scratch
    }

    /// Makes the stand-in `indra-ocr` log its call, then run `body`.
    fn ocr(&self, body: &str) {
        let ocr = self.0.join("bin/indra-ocr");
        fs::write(
            &ocr,
            format!("#!/bin/bash\necho \"# OCR of $1\" >> \"$XDG_CACHE_HOME/calls\"\n{body}\n"),
        )
        .expect("ocr");
        fs::set_permissions(&ocr, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    fn calls(&self) -> usize {
        fs::read_to_string(self.0.join("cache/calls")).map_or(0, |calls| calls.lines().count())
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
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("chmod");
    }

    /// `pdf-ocr --tack-hook opencode` for a `read` of `file`.
    fn read(&self, file: &str) -> Value {
        self.read_with(
            file,
            &json!({ "output": "OUT", "content": [{ "type": "text", "text": "orig" }] }),
        )
    }

    /// The same for a read that returned `result`.
    fn read_with(&self, file: &str, result: &Value) -> Value {
        self.read_in("docs", file, result)
    }

    /// The same in a session whose project is `folder`.
    fn read_in(&self, folder: &str, file: &str, result: &Value) -> Value {
        tack_exec();
        let event = json!({
            "hook": "ToolAfter",
            "payload": {
                "tool": "read",
                "input": { "filePath": file },
                "result": result,
            },
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_pdf-ocr"))
            .args(["--tack-hook", "opencode"])
            .current_dir(self.0.join(folder))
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

    /// What each span of the plugin's log names and how it ended, oldest first.
    fn ran(&self) -> Vec<(String, Value)> {
        fs::read_to_string(self.0.join("state/pdf-ocr/spans.jsonl"))
            .expect("spans")
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter_map(|span| Some((span["name"].as_str()?.to_owned(), span["outcome"].clone())))
            .collect()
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

/// The original test's first read, by its data.
fn media() -> Value {
    json!({
        "output": { "type": "media", "uri": "file://x", "mime": "application/pdf", "name": "doc.pdf" },
        "content": [{ "type": "file", "uri": "file://x", "mime": "application/pdf" }],
        "metadata": { "pageCount": 2 },
    })
}

fn orig() -> Value {
    json!({ "content": [{ "type": "text", "text": "orig" }] })
}

#[test]
fn leaves_non_pdf_reads_completely_unchanged() {
    let scratch = Scratch::new("non-pdf");
    scratch.grant();
    let original = json!({ "content": [{ "type": "text", "text": "file text" }] });

    assert_eq!(
        scratch.read_with("notes.txt", &original),
        json!({ "verdict": "allow" })
    );
    assert_eq!(scratch.calls(), 0);
}

#[test]
fn ocrs_a_pdf_prepends_text_then_serves_the_cache() {
    let scratch = Scratch::new("ocr");
    scratch.grant();

    let first = scratch.read_with("doc.pdf", &media());
    let second = scratch.read_with("doc.pdf", &media());

    assert_eq!(first["verdict"], "rewrite", "{first}");
    let result = &first["payload"]["result"];
    assert_eq!(
        result["content"][0],
        json!({ "type": "text", "text": "# OCR text\n" })
    );
    assert_eq!(result["content"][1], media()["content"][0]);
    assert_eq!(result["metadata"]["ocr"]["cached"], false);
    assert_eq!(result["metadata"]["pageCount"], 2);
    assert_eq!(result["output"]["ocr"], "# OCR text\n");
    assert_eq!(result["output"]["type"], "media");
    assert_eq!(result["output"]["uri"], "file://x");
    assert_eq!(result["output"]["mime"], "application/pdf");
    assert_eq!(result["output"]["name"], "doc.pdf");
    let again = &second["payload"]["result"];
    assert_eq!(scratch.calls(), 1);
    assert_eq!(again["metadata"]["ocr"]["cached"], true);
    assert_eq!(
        again["content"][0],
        json!({ "type": "text", "text": "# OCR text\n" })
    );
    assert_eq!(again["output"]["ocr"], "# OCR text\n");
    // Only the first read ran the program, which its span shows.
    let rewrite = || ("ToolAfter".to_owned(), json!("rewrite"));
    assert_eq!(
        scratch.ran(),
        [rewrite(), ("ocr".to_owned(), json!("ok")), rewrite()]
    );
}

/// Shell scripts silence a program with `/dev/null`, which needs no grant.
#[test]
fn an_ocr_script_may_write_to_dev_null() {
    let scratch = Scratch::new("dev-null");
    scratch.grant();
    scratch.ocr("echo noise 2>/dev/null >/dev/null && echo '# OCR text'");

    let verdict = scratch.read_with("doc.pdf", &orig());

    assert_eq!(
        verdict["payload"]["result"]["output"]["ocr"], "# OCR text\n",
        "{verdict}"
    );
}

/// The sandbox refuses a worker its own folder when that is not granted.
#[test]
fn a_granted_pdf_is_read_from_a_project_that_is_not_granted() {
    let scratch = Scratch::new("elsewhere");
    scratch.grant();
    let pdf = scratch.0.join("docs/doc.pdf");

    let verdict = scratch.read_in("home", &pdf.display().to_string(), &orig());

    assert_eq!(
        verdict["payload"]["result"]["output"]["ocr"], "# OCR text\n",
        "{verdict}"
    );
}

#[test]
fn falls_back_to_original_result_plus_a_note_when_ocr_fails() {
    let scratch = Scratch::new("fails");
    scratch.grant();
    scratch.ocr("echo 'CLI missing' >&2; exit 1");

    let verdict = scratch.read_with("doc.pdf", &orig());

    let result = &verdict["payload"]["result"];
    let reason = "exec_failed indra-ocr: exit status: 1: CLI missing";
    let note = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(note.contains("OCR skipped"), "{verdict}");
    assert!(note.contains("CLI missing"), "{verdict}");
    assert_eq!(result["content"][1], orig()["content"][0]);
    assert_eq!(result["metadata"]["ocr"]["error"], reason);
    assert_eq!(result["output"]["ocr"], format!("[OCR skipped: {reason}]"));
    let failed = json!({ "failed": "exec_failed" });
    assert_eq!(scratch.ran()[1], ("ocr".to_owned(), failed));
}

/// An OCR stopped part way, as by a signal, is a note: the read goes on.
#[test]
fn abort_handling_forwards_the_signal_and_stays_non_fatal() {
    let scratch = Scratch::new("abort");
    scratch.grant();
    scratch.ocr("kill -TERM $$");

    let verdict = scratch.read_with("doc.pdf", &orig());

    let result = &verdict["payload"]["result"];
    let note = result["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        note.starts_with("[OCR skipped: exec_failed indra-ocr: signal: 15"),
        "{verdict}"
    );
    assert_eq!(result["content"][1], orig()["content"][0]);
}

#[test]
fn propagates_errors_from_the_original_read_and_never_runs_ocr() {
    let scratch = Scratch::new("denied");
    scratch.grant();

    let verdict = scratch.read_with("doc.pdf", &json!({ "error": "denied" }));

    assert_eq!(verdict, json!({ "verdict": "allow" }));
    assert_eq!(scratch.calls(), 0);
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
