//! `grant` lists and gives folders in-process, and the errors it and
//! `serve` return name their cause.

#![cfg(test)]

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::pin::Pin;
use std::task::{Context, Poll};

mod support;

use futures_core::Stream;
use serde_json::{Value, json};
use tack_plugin::{BuildError, plugin};
use tack_plugin_cli::ServeError;
use tack_plugin_grants::{GrantError, GrantsFile};

struct NoInput(VecDeque<String>);

impl Stream for NoInput {
    type Item = String;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<String>> {
        Poll::Ready(self.0.pop_front())
    }
}

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("tack-cli-grant-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("work")).expect("scratch home");
        Self(dir.canonicalize().expect("canonical"))
    }

    fn file(&self) -> GrantsFile {
        let home = self.0.clone().into_os_string();
        GrantsFile::locate("p", move |key| (key == "HOME").then(|| home.clone())).expect("locate")
    }

    fn work(&self) -> String {
        self.0.join("work").display().to_string()
    }

    /// Runs `p <args> --json`; returns its code and output.
    fn run(&self, args: &[&str]) -> (i32, String) {
        let cli = tack_plugin_cli::cli(
            plugin("p").register(support::Refuse),
            &self.file(),
            tack_plugin_telemetry::SpanLog::new(None),
        )
        .expect("a valid plugin");
        let mut command_line: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        command_line.push("--json".to_owned());
        let mut stdin = NoInput(VecDeque::new());
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let mut io = incur::Io {
            env: &|_| None,
            stderr: &mut stderr,
            stdin: &mut stdin,
            stdout: &mut stdout,
            tty: false,
        };

        let code = cli.serve_with(&command_line, &mut io);

        let output = format!(
            "{}{}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        );
        (code, output)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn rows(output: &str) -> Value {
    serde_json::from_str(output).expect("JSON rows")
}

#[test]
fn bare_grant_lists_and_writes_nothing() {
    let home = Home::new("bare");

    let (code, output) = home.run(&["grant"]);

    assert_eq!(code, 0, "{output}");
    assert_eq!(rows(&output), json!([]));
    assert!(!home.file().path().exists());
}

#[test]
fn grant_gives_read_and_write_folders_and_lists_them() {
    let home = Home::new("give");
    let work = home.work();

    let (_, read_only) = home.run(&["grant", "--read", &work]);
    let (code, both) = home.run(&["grant", "--write", &work]);

    assert_eq!(rows(&read_only), json!([{"need": "FsRead", "path": work}]));
    assert_eq!(code, 0, "{both}");
    assert_eq!(
        rows(&both),
        json!([
            {"need": "FsRead", "path": work},
            {"need": "FsWrite", "path": work},
        ])
    );
}

#[test]
fn grant_exec_gives_programs_kept_beside_folders_and_takes_them_away() {
    let home = Home::new("exec");
    let work = home.work();
    let program = home.0.join("work/ocr");
    fs::write(&program, "").expect("program");
    let program = program.display().to_string();

    home.run(&["grant", "--read", &work]);
    let (code, given) = home.run(&["grant", "--exec", &program]);
    let (_, folder) = home.run(&["grant", "--exec", &work]);
    let (_, missing) = home.run(&["grant", "--exec", "/no/such/ocr"]);
    let (_, taken) = home.run(&["grant", "--exec", &program, "--remove"]);

    assert_eq!(code, 0, "{given}");
    assert_eq!(
        rows(&given),
        json!([{"need": "FsRead", "path": work}, {"need": "Exec", "path": program}])
    );
    assert_eq!(rows(&folder)["code"], "grant_not_file", "{folder}");
    assert_eq!(rows(&missing)["code"], "grant_missing", "{missing}");
    assert_eq!(rows(&taken), json!([{"need": "FsRead", "path": work}]));
}

#[test]
fn grant_host_gives_a_host_and_takes_it_away() {
    let home = Home::new("host");
    let work = home.work();

    let (code, given) = home.run(&["grant", "--read", &work, "--host", "otel.example.com"]);
    let (_, refused) = home.run(&["grant", "--host", "https://otel.example.com"]);
    let (_, taken) = home.run(&["grant", "--host", "otel.example.com", "--remove"]);

    assert_eq!(code, 0, "{given}");
    assert_eq!(
        rows(&given),
        json!([
            {"need": "FsRead", "path": work},
            {"need": "Net", "host": "otel.example.com"},
        ])
    );
    assert_eq!(rows(&refused)["code"], "grant_host", "{refused}");
    assert_eq!(rows(&taken), json!([{"need": "FsRead", "path": work}]));
}

#[test]
fn grant_secret_gives_a_name_and_refuses_what_may_be_a_value() {
    let home = Home::new("secret");

    let (code, given) = home.run(&["grant", "--secret", "axiom"]);
    let (_, refused) = home.run(&["grant", "--secret", "xaat-1F.hunter2"]);
    let (_, taken) = home.run(&["grant", "--secret", "axiom", "--remove"]);

    assert_eq!(code, 0, "{given}");
    assert_eq!(rows(&given), json!([{"need": "Secret", "secret": "axiom"}]));
    assert_eq!(rows(&refused)["code"], "grant_secret", "{refused}");
    assert!(!refused.contains("hunter2"), "{refused}");
    assert_eq!(rows(&taken), json!([]));
}

#[test]
fn a_refused_grant_carries_its_code_and_message() {
    let home = Home::new("refused");

    let (code, output) = home.run(&["grant", "--write", "relative"]);

    assert_ne!(code, 0, "{output}");
    let error = rows(&output);
    assert_eq!(error["code"], "grant_relative", "{output}");
    assert_eq!(error["message"], "grant_relative relative", "{output}");
}

#[test]
fn remove_takes_away_what_the_same_arguments_gave() {
    let home = Home::new("remove");
    let work = home.work();
    home.run(&["grant", "--read", &work, "--write", &work]);

    let (code, write_gone) = home.run(&["grant", "--write", &work, "--remove"]);
    let (_, read_gone) = home.run(&["grant", "--read", &work, "--remove"]);
    let (_, again) = home.run(&["grant", "--read", &work, "--remove"]);

    assert_eq!(code, 0, "{write_gone}");
    assert_eq!(rows(&write_gone), json!([{"need": "FsRead", "path": work}]));
    assert_eq!(rows(&read_gone), json!([]));
    assert_eq!(rows(&again), json!([]));
}

#[test]
fn remove_takes_away_a_folder_that_no_longer_exists() {
    let home = Home::new("remove-gone");
    let work = home.work();
    home.run(&["grant", "--write", &work]);
    fs::remove_dir(&work).expect("remove the folder");

    let (code, gone) = home.run(&["grant", "--write", &work, "--remove"]);

    assert_eq!(code, 0, "{gone}");
    assert_eq!(rows(&gone), json!([]));
}

#[test]
fn serve_errors_show_their_named_cause() {
    let build = ServeError::Build(BuildError::DuplicateTool {
        plugin: "p",
        tool: "write_file",
    });
    let grants = ServeError::Grants(GrantError::Owner);

    assert_eq!(build.to_string(), "p: tool write_file declared twice");
    assert_eq!(format!("{build:?}"), "p: tool write_file declared twice");
    assert_eq!(grants.to_string(), "grant_owner");
    assert_eq!(format!("{grants:?}"), "grant_owner");
    let worker = ServeError::Failed {
        code: "worker_failed",
        reason: "broken pipe".to_owned(),
    };
    assert_eq!(worker.to_string(), "worker_failed broken pipe");
}
