//! `skills add` writes one Agent Skill per granted tool, telling an agent how
//! to run it from the CLI; `skills add --remove` deletes them again.
//!
//! Each skill is a `<plugin>-<command>/SKILL.md` folder in `~/.agents/skills`
//! (Codex, `OpenCode`, Pi) and in Claude Code's `skills` folder.

use std::fmt::{self, Write};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use incur::{Cli, Command, Context, Schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::manifest::{Manifest, ToolInfo};

/// The arguments of `skills add`.
#[derive(Deserialize, Schema)]
struct Options {
    /// Delete the skills this command wrote instead.
    #[serde(default)]
    remove: bool,
}

/// One skill folder written or removed.
#[derive(Debug, PartialEq, Eq, Serialize)]
struct Row {
    skill: String,
    path: String,
}

/// The `skills` group with its `add` command.
pub fn group(manifest: Arc<Manifest>) -> Cli {
    let add = Command::new()
        .description("Write a skill per granted tool for coding agents; --remove deletes them")
        .mcp(false)
        .run(
            move |c: Context<(), Options>| -> Result<Vec<Row>, incur::Error> {
                let binary = crate::binary()?;
                let result = if c.options.remove {
                    remove(&manifest)
                } else {
                    add(&manifest, &binary)
                };
                result.map_err(|error| incur::Error::new("skills_failed", error.to_string()))
            },
        );

    Cli::new("skills")
        .description("Agent skills for the plugin's tools")
        .command("add", add)
}

fn folders(manifest: &Manifest) -> [PathBuf; 2] {
    [
        manifest.homes.home.join(".agents/skills"),
        manifest.homes.claude.join("skills"),
    ]
}

/// An I/O failure and the path it happened at.
#[derive(Debug)]
struct Failed {
    path: PathBuf,
    source: io::Error,
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "skills_failed {}: {}", self.path.display(), self.source)
    }
}

impl std::error::Error for Failed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> Failed + '_ {
    move |source| Failed {
        path: path.to_path_buf(),
        source,
    }
}

fn add(manifest: &Manifest, binary: &Path) -> Result<Vec<Row>, Failed> {
    let mut rows = Vec::new();
    for tool in manifest.granted() {
        let id = id(manifest, tool);
        let text = render(manifest.name, binary, tool);
        for folder in folders(manifest) {
            let dir = folder.join(&id);
            let skill = dir.join("SKILL.md");
            fs::create_dir_all(&dir).map_err(at(&dir))?;
            fs::write(&skill, &text).map_err(at(&skill))?;
            rows.push(row(&id, &dir));
        }
    }
    Ok(rows)
}

/// Deletes each tool's skill folder this command wrote, granted or not: one
/// whose `SKILL.md` names the skill. A folder holding anything else is kept.
fn remove(manifest: &Manifest) -> Result<Vec<Row>, Failed> {
    let mut rows = Vec::new();
    for tool in &manifest.tools {
        let id = id(manifest, tool);
        for folder in folders(manifest) {
            let dir = folder.join(&id);
            let skill = dir.join("SKILL.md");
            if !written_by_us(&skill, &id) {
                continue;
            }
            fs::remove_file(&skill).map_err(at(&skill))?;
            if fs::remove_dir(&dir).is_ok() {
                rows.push(row(&id, &dir));
            }
        }
    }
    Ok(rows)
}

fn written_by_us(skill: &Path, id: &str) -> bool {
    let regular = fs::symlink_metadata(skill).is_ok_and(|meta| meta.is_file());
    regular
        && fs::read_to_string(skill)
            .is_ok_and(|text| text.starts_with(&format!("---\nname: {id}\n")))
}

fn row(id: &str, dir: &Path) -> Row {
    Row {
        skill: id.to_owned(),
        path: dir.display().to_string(),
    }
}

/// The skill's id: the plugin's name and the tool's command.
fn id(manifest: &Manifest, tool: &ToolInfo) -> String {
    format!("{}-{}", manifest.name, tool.command)
}

/// A tool's `SKILL.md`: what it does, the command line with its flags, and
/// what a refusal means.
fn render(plugin: &str, binary: &Path, tool: &ToolInfo) -> String {
    let command = format!("{} {}", binary.display(), tool.command);
    let flags = flags(&tool.input_schema);
    let description = format!(
        "{}, with the {plugin} CLI, inside folders the user granted. Use when asked to {} and {plugin} is installed.",
        tool.description.trim_end_matches('.'),
        tool.name.replace('_', " "),
    );
    let mut text = format!(
        "---\nname: {plugin}-{}\ndescription: {}\n---\n\n# {plugin} {}\n\n{}.\n\n",
        tool.command,
        Value::from(description),
        tool.command,
        tool.description.trim_end_matches('.'),
    );

    let _ = write!(text, "Run:\n\n    {command}");
    for flag in flags.iter().filter(|flag| flag.required && flag.cli) {
        let _ = write!(text, " --{} <{}>", flag.long, flag.name);
    }
    text.push_str("\n\n");
    text.push_str("| Flag | Type | Required | Meaning |\n| --- | --- | --- | --- |\n");
    for flag in &flags {
        let _ = writeln!(
            text,
            "| `--{}` | {} | {} | {} |",
            flag.long,
            flag.kind,
            if flag.required { "yes" } else { "no" },
            flag.description,
        );
    }
    if flags.iter().any(|flag| !flag.cli) {
        let _ = write!(
            text,
            "\nA list of objects cannot be passed as flags: call this tool through `{} --mcp` or the {plugin} native plugin instead.\n",
            binary.display()
        );
    }
    let _ = write!(
        text,
        "\nIt prints the result. `code: fs_denied` with a path means the operating system refused it because the folder is not granted: ask the user to run `{} grant --read <folder>` or `--write <folder>`. Never grant folders yourself.\n",
        binary.display()
    );
    let _ = write!(
        text,
        "\nIf the command itself is hard to use, report it, without file content or secrets:\n\n    {} friction-log --title <title> --expected <text> --actual <text>\n",
        binary.display()
    );
    text
}

struct Flag {
    name: String,
    long: String,
    kind: String,
    required: bool,
    description: String,
    /// Whether a flag can carry the value: not a list of objects.
    cli: bool,
}

fn flags(schema: &Value) -> Vec<Flag> {
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |names| {
            names.iter().filter_map(Value::as_str).collect()
        });
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Vec::new();
    };

    properties
        .iter()
        .map(|(name, property)| {
            let text = |pointer| property.pointer(pointer).and_then(Value::as_str);
            let kind = text("/type").unwrap_or("value");
            let items = text("/items/type");
            Flag {
                name: name.clone(),
                long: kebab(name),
                kind: items.map_or_else(|| kind.to_owned(), |items| format!("{kind} of {items}")),
                required: required.contains(&name.as_str()),
                description: text("/description").unwrap_or_default().replace('|', "\\|"),
                cli: items != Some("object"),
            }
        })
        .collect()
}

/// `excludePatterns` → `exclude-patterns`, as incur names flags.
fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('-');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::testing::Scratch;

    #[test]
    fn a_failure_names_its_path_and_keeps_its_cause() {
        use std::error::Error as _;

        let failed = at(Path::new("/s/SKILL.md"))(io::Error::other("disk full"));

        assert_eq!(failed.to_string(), "skills_failed /s/SKILL.md: disk full");
        assert_eq!(
            failed.source().map(ToString::to_string).as_deref(),
            Some("disk full")
        );
    }

    #[test]
    fn camel_case_fields_are_kebab_flags() {
        assert_eq!(kebab("excludePatterns"), "exclude-patterns");
        assert_eq!(kebab("dryRun"), "dry-run");
        assert_eq!(kebab("path"), "path");
    }

    #[test]
    fn a_skill_shows_the_command_its_flags_and_the_deny() {
        let tool = ToolInfo {
            name: "edit_file",
            command: "edit-file".to_owned(),
            description: "Replace text",
            input_schema: json!({
                "type": "object",
                "required": ["path", "edits"],
                "properties": {
                    "path": {"type": "string", "description": "The file"},
                    "edits": {"type": "array", "items": {"type": "object"}, "description": "a|b"},
                    "dryRun": {"type": "boolean", "description": "Only show"},
                },
            }),
            granted: true,
            limit: tack_plugin::DEFAULT_LIMIT,
        };

        let text = render("fs", Path::new("/bin/fs"), &tool);

        assert!(text.starts_with("---\nname: fs-edit-file\ndescription: \"Replace text, with the fs CLI, inside folders the user granted. Use when asked to edit file and fs is installed.\"\n---\n"), "{text}");
        assert!(
            text.contains("    /bin/fs edit-file --path <path>\n"),
            "{text}"
        );
        assert!(
            text.contains("| `--dry-run` | boolean | no | Only show |"),
            "{text}"
        );
        assert!(
            text.contains("| `--edits` | array of object | yes | a\\|b |"),
            "{text}"
        );
        assert!(text.contains("through `/bin/fs --mcp`"), "{text}");
        assert!(text.contains("`/bin/fs grant --read <folder>`"), "{text}");
        assert!(text.contains("    /bin/fs friction-log --title"), "{text}");
    }

    #[test]
    fn flags_alone_need_no_pointer_to_mcp() {
        let tool = ToolInfo {
            name: "read_file",
            command: "read-file".to_owned(),
            description: "Read",
            input_schema: json!({"properties": {"path": {"type": "string"}}}),
            granted: true,
            limit: tack_plugin::DEFAULT_LIMIT,
        };

        let text = render("fs", Path::new("/bin/fs"), &tool);

        assert!(!text.contains("--mcp"), "{text}");
        assert!(text.contains("    /bin/fs read-file\n"), "{text}");
    }

    #[test]
    fn add_writes_granted_skills_to_both_folders_and_remove_takes_only_its_own() {
        let scratch = Scratch::new("skills");
        let manifest = scratch.manifest(None, None);
        let ours = |folder: &str| scratch.0.join(folder).join("fs-read-file");
        let foreign = scratch.0.join("home/.agents/skills/fs-write-file");
        fs::create_dir_all(&foreign).expect("foreign");
        fs::write(foreign.join("SKILL.md"), "---\nname: someone-else\n---\n").expect("foreign");

        let added = add(&manifest, Path::new("/bin/fs")).expect("add");

        assert_eq!(
            added,
            [
                row("fs-read-file", &ours("home/.agents/skills")),
                row("fs-read-file", &ours("claude/skills")),
            ]
        );
        let skill = fs::read_to_string(ours("claude/skills").join("SKILL.md")).expect("skill");
        assert_eq!(
            skill,
            render("fs", Path::new("/bin/fs"), &manifest.tools[0])
        );
        assert!(
            !scratch.0.join("claude/skills/fs-write-file").exists(),
            "ungranted"
        );

        fs::write(ours("claude/skills").join("notes.md"), "mine").expect("notes");
        let removed = remove(&manifest).expect("remove");

        assert_eq!(removed, [row("fs-read-file", &ours("home/.agents/skills"))]);
        assert!(!ours("home/.agents/skills").exists());
        assert!(ours("claude/skills").join("notes.md").is_file());
        assert!(!ours("claude/skills").join("SKILL.md").exists());
        assert!(foreign.join("SKILL.md").is_file(), "not ours");
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_named() {
        let scratch = Scratch::new("skills-blocked");
        let manifest = scratch.manifest(None, None);
        let skills = scratch.0.join("home/.agents/skills");
        fs::create_dir_all(skills.parent().expect("parent")).expect("home");
        fs::write(&skills, "a file where the folder goes").expect("file");

        let error = add(&manifest, Path::new("/bin/fs")).expect_err("blocked");

        let shown = format!("skills_failed {}: ", skills.join("fs-read-file").display());
        assert!(error.to_string().starts_with(&shown), "{error}");
    }

    #[test]
    fn only_a_regular_skill_file_naming_the_skill_is_ours() {
        let scratch = Scratch::new("ours");
        let skill = scratch.0.join("SKILL.md");
        let link = scratch.0.join("link.md");
        fs::write(&skill, "---\nname: fs-x\ndescription: d\n---\n").expect("skill");
        std::os::unix::fs::symlink(&skill, &link).expect("link");

        assert!(written_by_us(&skill, "fs-x"));
        assert!(!written_by_us(&skill, "fs-y"));
        assert!(!written_by_us(&link, "fs-x"));
        assert!(!written_by_us(&scratch.0.join("missing"), "fs-x"));
    }
}
