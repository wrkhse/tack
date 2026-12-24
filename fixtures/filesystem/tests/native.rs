//! `skills add` and `install <harness>` write what each harness reads, naming
//! the binary by its absolute path; `--remove` takes exactly
//! that away.

#![cfg(test)]

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Scratch, all};
use serde_json::{Value, json};

fn binary() -> PathBuf {
    fs::canonicalize(env!("CARGO_BIN_EXE_filesystem")).expect("binary")
}

/// A scratch home with a read grant, and the plugin run with `args`.
fn run(scratch: &Scratch, args: &[&str]) -> String {
    let out = command(scratch)
        .args(args)
        .output()
        .expect("run filesystem");
    assert!(out.status.success(), "{}", all(&out));
    all(&out)
}

fn command(scratch: &Scratch) -> Command {
    let mut command = scratch.filesystem();
    command
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("PI_CODING_AGENT_DIR");
    command
}

fn read_only(name: &str) -> Scratch {
    let scratch = Scratch::new(name);
    scratch.grant(&["--read".as_ref(), scratch.0.as_os_str()]);
    scratch
}

/// The tool names the installed Pi script registers when node loads it with
/// a stand-in `pi`: it asks the real `filesystem --mcp` for them. `None`
/// when node is not on `PATH`, which CI refuses with `TACK_REQUIRE_NODE`.
fn loaded(scratch: &Scratch, script: &Path) -> Option<Vec<String>> {
    let Some(node) = which("node") else {
        assert!(
            std::env::var_os("TACK_REQUIRE_NODE").is_none(),
            "TACK_REQUIRE_NODE is set but node is not on PATH"
        );
        eprintln!("node is not on PATH: the loaded-script check is skipped");
        return None;
    };
    let driver = format!(
        "const names = []; \
         const pi = {{ registerTool: (t) => names.push(t.name), on() {{}} }}; \
         await (await import({script:?})).default(pi); \
         console.log(JSON.stringify(names)); process.exit(0);",
        script = script.display().to_string()
    );
    let out = Command::new(node)
        .args(["--input-type=module", "-e", &driver])
        .env("HOME", scratch.home())
        .env_remove("XDG_CONFIG_HOME")
        .output()
        .expect("run node");
    assert!(out.status.success(), "{}", all(&out));

    Some(serde_json::from_slice(&out.stdout).expect("JSON names"))
}

fn which(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|folder| folder.join(program))
        .find(|path| path.is_file())
}

fn json_file(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).expect("file")).expect("JSON")
}

#[test]
fn skills_add_writes_a_skill_per_granted_tool_in_both_folders_and_remove_deletes_them() {
    let scratch = read_only("skills");
    let home = scratch.home();
    let stranger = home.join(".agents/skills/other/SKILL.md");
    fs::create_dir_all(stranger.parent().expect("parent")).expect("stranger");
    fs::write(&stranger, "---\nname: other\n---\n").expect("stranger");

    run(&scratch, &["skills", "add"]);

    for folder in [home.join(".agents/skills"), home.join(".claude/skills")] {
        for tool in ["read-text-file", "list-directory", "search-files"] {
            let skill = fs::read_to_string(folder.join(format!("filesystem-{tool}/SKILL.md")))
                .expect("a skill per granted tool");
            assert!(
                skill.starts_with(&format!("---\nname: filesystem-{tool}\n")),
                "{skill}"
            );
            assert!(
                skill.contains(&format!("    {} {tool} --path <path>", binary().display())),
                "{skill}"
            );
        }
        assert!(!folder.join("filesystem-write-file").exists(), "ungranted");
    }

    run(&scratch, &["skills", "add", "--remove"]);

    let left: Vec<_> = fs::read_dir(home.join(".agents/skills"))
        .expect("folder")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(left, ["other"]);
    assert!(
        fs::read_dir(home.join(".claude/skills"))
            .expect("folder")
            .next()
            .is_none()
    );
}

#[test]
fn skills_add_follows_claude_config_dir() {
    let scratch = read_only("skills-claude");
    let claude = scratch.0.join("claude");

    let out = command(&scratch)
        .env("CLAUDE_CONFIG_DIR", &claude)
        .args(["skills", "add"])
        .output()
        .expect("run");

    assert!(out.status.success(), "{}", all(&out));
    assert!(
        claude
            .join("skills/filesystem-list-directory/SKILL.md")
            .is_file()
    );
}

#[test]
fn opencode_and_pi_get_a_script_that_lists_the_granted_tools_live() {
    let scratch = read_only("scripts");
    let home = scratch.home();
    let files = [
        (
            "opencode",
            home.join(".config/opencode/plugins/filesystem/index.js"),
            "ctx.tool.transform",
        ),
        (
            "pi",
            home.join(".pi/agent/extensions/filesystem/index.js"),
            "pi.registerTool",
        ),
    ];

    for (harness, path, registers) in &files {
        run(&scratch, &["install", harness]);

        let script = fs::read_to_string(path).expect("script");
        let line = |name: &str| {
            script
                .lines()
                .find_map(|line| line.strip_prefix(&format!("const {name} = ")))
                .and_then(|value| value.strip_suffix(';'))
                .and_then(|value| serde_json::from_str::<Value>(value).ok())
        };
        assert!(script.starts_with(&format!("// Generated by `filesystem install {harness}`")));
        assert_eq!(line("BIN"), Some(json!(binary())));
        assert!(
            script.contains(registers) && script.contains("spawn(BIN, [\"--mcp\"]"),
            "{script}"
        );
    }

    if let Some(names) = loaded(&scratch, &files[1].1) {
        let read_only = [
            "friction_log",
            "list_directory",
            "read_text_file",
            "search_files",
        ];
        assert_eq!(names, read_only.map(|name| format!("filesystem_{name}")));

        scratch.grant_write();
        let all = loaded(&scratch, &files[1].1).expect("node ran before");
        assert_eq!(
            all.len(),
            7,
            "a write grant shows without a new install: {all:?}"
        );
    }

    for (harness, path, _) in &files {
        run(&scratch, &["install", harness, "--remove"]);
        assert!(!path.exists());
        assert!(!path.parent().expect("plugin folder").exists());
        assert!(
            path.parent()
                .and_then(Path::parent)
                .expect("plugins")
                .exists()
        );
    }
}

#[test]
fn claude_gets_a_skills_directory_plugin_bundling_the_mcp_server() {
    let scratch = read_only("claude");
    let manifest = scratch
        .home()
        .join(".claude/skills/filesystem/.claude-plugin/plugin.json");

    run(&scratch, &["install", "claude"]);

    let plugin = json_file(&manifest);
    assert_eq!(plugin["name"], "filesystem");
    assert_eq!(
        plugin["mcpServers"],
        json!({"filesystem": {"command": binary(), "args": ["--mcp"]}})
    );

    run(&scratch, &["install", "claude", "--remove"]);
    assert!(!scratch.home().join(".claude/skills/filesystem").exists());
}

#[test]
fn codex_gets_a_local_marketplace_added_through_its_own_cli() {
    let scratch = read_only("codex");
    let bin = scratch.0.join("bin");
    let log = scratch.0.join("codex.log");
    fs::create_dir_all(&bin).expect("bin");
    let fake = bin.join("codex");
    fs::write(
        &fake,
        format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display()),
    )
    .expect("fake");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let root = scratch.home().join(".config/filesystem/codex");
    let codex = |args: &[&str]| {
        let out = command(&scratch)
            .env("PATH", &path)
            .args(args)
            .output()
            .expect("run");
        assert!(out.status.success(), "{}", all(&out));
    };

    codex(&["install", "codex"]);

    let marketplace = json_file(&root.join(".agents/plugins/marketplace.json"));
    let servers = json_file(&root.join("plugins/filesystem/.mcp.json"));
    let plugin = json_file(&root.join("plugins/filesystem/.codex-plugin/plugin.json"));
    assert_eq!(marketplace["name"], "tack-filesystem");
    assert_eq!(
        marketplace["plugins"][0]["source"],
        json!({"source": "local", "path": "./plugins/filesystem"})
    );
    assert_eq!(plugin["mcpServers"], "./.mcp.json");
    assert_eq!(
        servers["mcpServers"]["filesystem"],
        json!({
            "command": binary(),
            "args": ["--mcp"],
            "env_vars": ["HOME",
            "XDG_CACHE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME"],
            "tool_timeout_sec": 75,
        })
    );

    codex(&["install", "codex", "--remove"]);

    let calls = fs::read_to_string(&log).expect("codex calls");
    assert_eq!(
        calls,
        format!(
            "plugin remove filesystem@tack-filesystem\n\
             plugin marketplace remove tack-filesystem\n\
             plugin marketplace add {}\n\
             plugin add filesystem@tack-filesystem\n\
             plugin remove filesystem@tack-filesystem\n\
             plugin marketplace remove tack-filesystem\n",
            root.display()
        )
    );
    assert!(!root.exists());
}

#[test]
fn a_failing_codex_fails_install_by_name() {
    let scratch = read_only("codex-missing");
    let bin = scratch.0.join("bin");
    fs::create_dir_all(&bin).expect("bin");
    let fake = bin.join("codex");
    fs::write(&fake, "#!/bin/sh\necho nope >&2\nexit 2\n").expect("fake");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");

    let out = command(&scratch)
        .env("PATH", &bin)
        .args(["install", "codex"])
        .output()
        .expect("run");

    let output = all(&out);
    assert!(!out.status.success(), "{output}");
    assert!(output.contains("code: install_failed"), "{output}");
    assert!(output.contains("codex plugin marketplace add"), "{output}");
    assert!(output.contains("nope"), "{output}");
}
