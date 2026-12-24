//! `filesystem grant` writes `grants.toml`, and a tool whose needs are not
//! granted is neither listed nor callable, over the CLI and `--mcp`.

#![cfg(test)]

mod common;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use common::{Scratch, all, session};
use serde_json::{Value, json};

fn tools_list(scratch: &Scratch) -> Vec<Value> {
    let responses = session(
        scratch,
        &[json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})],
    );

    responses[1]["result"]["tools"]
        .as_array()
        .expect("tools")
        .clone()
}

fn call_write_file(scratch: &Scratch) -> Value {
    let target = scratch.0.join("notes.md");
    let responses = session(
        scratch,
        &[
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {
                "name": "write_file",
                "arguments": {"path": target, "content": "hi"},
            }}),
        ],
    );

    responses[1].clone()
}

fn names(scratch: &Scratch) -> Vec<Value> {
    tools_list(scratch)
        .iter()
        .map(|tool| tool["name"].clone())
        .collect()
}

/// Whether `--help` lists `command` with `description`.
fn lists(help: &str, command: &str, description: &str) -> bool {
    help.lines()
        .any(|line| line.trim_start().strip_prefix(command).map(str::trim) == Some(description))
}

fn help(scratch: &Scratch) -> String {
    let out = scratch
        .filesystem()
        .arg("--help")
        .output()
        .expect("run --help");
    assert!(out.status.success(), "output: {}", all(&out));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The canonical scratch folder, as `grant` stores it.
fn real(scratch: &Scratch, name: &str) -> String {
    let folder = scratch.0.join(name);
    fs::create_dir_all(&folder).expect("make folder");
    folder
        .canonicalize()
        .expect("canonical")
        .display()
        .to_string()
}

#[test]
fn grant_writes_grants_toml_and_bare_grant_lists_it() {
    let scratch = Scratch::new("grant");
    let work = real(&scratch, "work");
    let reference = real(&scratch, "reference");

    let empty = scratch.grant(&[]);
    assert_eq!(String::from_utf8_lossy(&empty.stdout).trim(), "[]");
    assert!(!scratch.grants_toml().exists(), "listing must not write");

    scratch.grant(&[
        "--write".as_ref(),
        OsStr::new(&work),
        "--read".as_ref(),
        OsStr::new(&reference),
    ]);

    let toml = fs::read_to_string(scratch.grants_toml()).expect("grants.toml");
    assert_eq!(
        toml,
        format!("read = [\"{reference}\"]\nwrite = [\"{work}\"]\n")
    );
    let mode = fs::metadata(scratch.grants_toml())
        .expect("meta")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let folder = scratch
        .grants_toml()
        .parent()
        .expect("folder")
        .to_path_buf();
    assert_eq!(
        fs::metadata(folder).expect("meta").permissions().mode() & 0o777,
        0o700
    );

    let listed = scratch
        .filesystem()
        .args(["grant", "--json"])
        .output()
        .expect("run");
    let rows: Value = serde_json::from_slice(&listed.stdout).expect("JSON rows");
    assert_eq!(
        rows,
        json!([
            {"need": "FsRead", "path": reference},
            {"need": "FsWrite", "path": work},
        ])
    );
}

#[test]
fn grant_follows_xdg_config_home() {
    let scratch = Scratch::new("xdg");
    let work = real(&scratch, "work");
    let config = scratch.0.join("xdg");

    let out = scratch
        .filesystem()
        .env("XDG_CONFIG_HOME", &config)
        .args(["grant", "--write", &work])
        .output()
        .expect("run grant");

    assert!(out.status.success(), "output: {}", all(&out));
    assert!(config.join("filesystem/grants.toml").is_file());
    assert!(!scratch.grants_toml().exists());
}

#[test]
fn with_only_a_read_grant_the_write_tools_are_neither_listed_nor_callable() {
    let scratch = Scratch::new("ungranted");
    let reference = real(&scratch, "reference");
    scratch.grant(&["--read".as_ref(), OsStr::new(&reference)]);

    let help = help(&scratch);
    for command in ["write-file", "edit-file", "create-directory"] {
        assert!(!help.contains(command), "{help}");
    }
    assert_eq!(
        names(&scratch),
        [
            json!("friction_log"),
            json!("list_directory"),
            json!("read_text_file"),
            json!("search_files")
        ]
    );

    let out = scratch
        .filesystem()
        .args(["write-file", "--path"])
        .arg(scratch.0.join("notes.md"))
        .args(["--content", "hi"])
        .output()
        .expect("run write-file");
    assert!(!out.status.success(), "output: {}", all(&out));
    assert!(
        all(&out).contains("'write-file' is not a command"),
        "output: {}",
        all(&out)
    );

    let response = call_write_file(&scratch);
    assert!(
        response.to_string().contains("write_file"),
        "response: {response}"
    );
    assert_ne!(response["result"]["isError"], false, "response: {response}");
    assert!(response["result"]["content"][0]["text"] != "\"wrote\"");
    assert!(!scratch.0.join("notes.md").exists());
}

#[test]
fn with_a_write_grant_every_tool_is_listed_and_write_file_works() {
    let scratch = Scratch::new("granted");
    scratch.grant_write();

    assert!(lists(
        &help(&scratch),
        "write-file",
        "Create a file, or overwrite one"
    ));
    assert_eq!(
        names(&scratch),
        [
            json!("create_directory"),
            json!("edit_file"),
            json!("friction_log"),
            json!("list_directory"),
            json!("read_text_file"),
            json!("search_files"),
            json!("write_file"),
        ]
    );

    let response = call_write_file(&scratch);
    assert_ne!(response["result"]["isError"], true, "response: {response}");
    assert_eq!(
        fs::read_to_string(scratch.0.join("notes.md")).expect("written"),
        "hi"
    );
}

#[test]
fn grant_skills_and_install_are_not_served_over_mcp() {
    let scratch = Scratch::new("grant-mcp");
    scratch.grant_write();

    let names = names(&scratch);

    for hidden in ["grant", "skills", "skills_add", "install"] {
        assert!(!names.contains(&json!(hidden)), "tools: {names:?}");
    }
}

#[test]
fn unsafe_grant_folders_are_refused_by_name() {
    let scratch = Scratch::new("unsafe-folders");
    let work = scratch.0.join("work");
    fs::create_dir_all(&work).expect("work");
    let file = scratch.0.join("file");
    fs::write(&file, "").expect("file");
    let dotted = format!("{}/work/../work", scratch.0.display());
    let missing = scratch.0.join("missing");

    let cases: [(&OsStr, &str); 4] = [
        ("work".as_ref(), "grant_relative work"),
        (OsStr::new(&dotted), "grant_parent"),
        (missing.as_os_str(), "grant_missing"),
        (file.as_os_str(), "grant_not_folder"),
    ];

    for (folder, named) in cases {
        let out = scratch
            .filesystem()
            .args(["grant".as_ref(), "--write".as_ref(), folder])
            .output()
            .expect("run grant");

        assert!(!out.status.success(), "{folder:?}: {}", all(&out));
        assert!(all(&out).contains(named), "{folder:?}: {}", all(&out));
    }

    assert!(!scratch.grants_toml().exists());
}

#[test]
fn a_symlinked_folder_is_granted_as_its_target() {
    let scratch = Scratch::new("link-folder");
    let work = real(&scratch, "work");
    let link = scratch.0.join("link");
    symlink(&work, &link).expect("symlink");

    scratch.grant(&["--write".as_ref(), link.as_os_str()]);

    let toml = fs::read_to_string(scratch.grants_toml()).expect("grants.toml");
    assert_eq!(toml, format!("read = []\nwrite = [\"{work}\"]\n"));
}

/// Every command, `grant` included, refuses a hostile `grants.toml` by name.
fn assert_refused(scratch: &Scratch, named: &str) {
    for args in [&["--help"][..], &["grant"], &["--mcp"]] {
        let out = scratch
            .filesystem()
            .args(args)
            .output()
            .expect("run filesystem");

        assert!(!out.status.success(), "{args:?}: {}", all(&out));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(&format!("Error: {named}")),
            "{args:?}: {}",
            all(&out)
        );
    }
}

#[test]
fn a_symlinked_grants_toml_is_refused() {
    let scratch = Scratch::new("link-toml");
    scratch.grant_write();
    let elsewhere = scratch.0.join("elsewhere.toml");
    fs::rename(scratch.grants_toml(), &elsewhere).expect("move");
    symlink(&elsewhere, scratch.grants_toml()).expect("symlink");

    assert_refused(&scratch, "grant_symlink");
}

#[test]
fn a_grants_toml_others_can_write_is_refused() {
    let scratch = Scratch::new("loose-toml");
    scratch.grant_write();
    fs::set_permissions(scratch.grants_toml(), fs::Permissions::from_mode(0o622)).expect("chmod");

    assert_refused(&scratch, "grant_owner");
}

#[test]
fn a_config_folder_others_can_write_is_refused() {
    let scratch = Scratch::new("loose-folder");
    scratch.grant_write();
    let folder = scratch
        .grants_toml()
        .parent()
        .expect("folder")
        .to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o777)).expect("chmod");

    assert_refused(&scratch, "grant_owner");
}

#[test]
fn malformed_grants_toml_is_refused_by_name() {
    let scratch = Scratch::new("malformed");
    scratch.grant_write();

    for (text, named) in [
        ("host = []\n", "grant_parse"),
        ("write = [\"relative\"]\n", "grant_relative relative"),
        ("write = [\"/a/../b\"]\n", "grant_parent /a/../b"),
    ] {
        fs::write(scratch.grants_toml(), text).expect("write");

        assert_refused(&scratch, named);
    }
}
