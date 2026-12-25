use std::fmt::Write;

use serde::Deserialize;
use similar::TextDiff;
use tack::{Content, Cx, Deny, Schema, WriteFiles};

/// The arguments of `edit_file`.
#[derive(Deserialize, Schema)]
#[serde(rename_all = "camelCase")]
pub struct EditFile {
    /// The file to edit, inside a granted folder.
    path: tack::Path,
    /// Replacements applied in order, each to the first match; all or none.
    edits: Vec<Edit>,
    /// Show the diff without writing the file.
    dry_run: Option<bool>,
}

/// One replacement.
#[derive(Deserialize, Schema)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    /// The text to find: exact, or whole lines equal after trimming.
    old_text: String,
    /// The text to put in its place.
    new_text: String,
}

/// Replace text in a file, edit by edit, and show the diff
#[tack::handler]
pub async fn edit_file(args: EditFile, _: Cx, files: WriteFiles) -> Result<Content, Deny> {
    let original = files
        .read_to_string(&args.path)
        .await?
        .replace("\r\n", "\n");
    let edited = args
        .edits
        .iter()
        .try_fold(original.clone(), |text, edit| apply(&text, edit))
        .map_err(|reason| Deny::Invalid { reason })?;

    if args.dry_run != Some(true) {
        files.write(&args.path, &edited).await?;
    }

    Ok(Content::text(diff(
        &args.path.to_string(),
        &original,
        &edited,
    )))
}

/// `text` with `edit` applied to its first match, or why it did not match.
fn apply(text: &str, edit: &Edit) -> Result<String, String> {
    let old = edit.old_text.replace("\r\n", "\n");
    let new = edit.new_text.replace("\r\n", "\n");
    if old.is_empty() {
        return Err("oldText is empty".to_owned());
    }
    if text.contains(&old) {
        return Ok(text.replacen(&old, &new, 1));
    }

    let lines: Vec<&str> = text.split('\n').collect();
    let old_lines: Vec<&str> = old.split('\n').collect();
    let Some((start, first)) = find_trimmed(&lines, &old_lines) else {
        return Err(missed(&lines, &old_lines, &old));
    };
    let indent = indentation(first);
    let replaced = new
        .split('\n')
        .enumerate()
        .map(|(index, line)| reindent(line, index, indent, &old_lines));
    let before = lines.iter().take(start).map(|&line| line.to_owned());
    let after = lines
        .iter()
        .skip(start)
        .skip(old_lines.len())
        .map(|&line| line.to_owned());

    Ok(before
        .chain(replaced)
        .chain(after)
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The first line where every line of `old` follows, equal after trimming,
/// with its index.
fn find_trimmed<'a>(lines: &[&'a str], old: &[&str]) -> Option<(usize, &'a str)> {
    if old.is_empty() {
        return None;
    }
    let start = lines.windows(old.len()).position(|window| {
        window
            .iter()
            .zip(old)
            .all(|(line, old)| line.trim() == old.trim())
    })?;
    Some((start, lines.get(start)?))
}

/// A new line in the matched lines' indentation, as the reference server
/// does: the first takes the match's indentation, and each later one the
/// match's plus however much deeper it is than the old line at its index.
fn reindent(line: &str, index: usize, indent: &str, old: &[&str]) -> String {
    if index == 0 {
        return format!("{indent}{}", line.trim_start());
    }
    let old_indent = old.get(index).map_or("", |old| indentation(old));
    let new_indent = indentation(line);
    if old_indent.is_empty() || new_indent.is_empty() {
        return line.to_owned();
    }
    let extra = new_indent.len().saturating_sub(old_indent.len());
    format!("{indent}{}{}", " ".repeat(extra), line.trim_start())
}

fn indentation(line: &str) -> &str {
    line.strip_suffix(line.trim_start()).unwrap_or_default()
}

/// The error for an edit that matched nowhere, with the numbered lines that
/// came closest.
fn missed(lines: &[&str], old: &[&str], text: &str) -> String {
    let score = |start: usize| {
        old.iter()
            .zip(lines.iter().skip(start))
            .filter(|(old, line)| old.trim() == line.trim())
            .count()
    };
    let best = (0..lines.len()).max_by_key(|&start| (score(start), std::cmp::Reverse(start)));
    let mut message = format!("no match for oldText:\n{text}");
    if let Some(start) = best.filter(|&start| score(start) > 0) {
        message.push_str("\nclosest lines:");
        for (index, line) in lines.iter().enumerate().skip(start).take(old.len()) {
            let _ = write!(message, "\n{:>5}: {line}", index.saturating_add(1));
        }
    }
    message
}

/// A unified diff of `old` to `new`, fenced for Markdown.
fn diff(path: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .header(path, path)
        .to_string();

    format!("```diff\n{diff}```")
}

#[cfg(test)]
mod tests {
    use super::{Edit, apply, diff};

    fn edit(old: &str, new: &str) -> Edit {
        Edit {
            old_text: old.to_owned(),
            new_text: new.to_owned(),
        }
    }

    #[test]
    fn an_exact_match_replaces_only_the_first() {
        assert_eq!(apply("a b a", &edit("a", "c")), Ok("c b a".to_owned()));
    }

    #[test]
    fn trimmed_lines_match_and_take_the_first_lines_indentation() {
        let text = "fn f() {\n    let x = 1;\n        y();\n}";
        let found = apply(text, &edit("let x = 1;\n    y();", "let x = 2;\n    z();"));

        assert_eq!(
            found,
            Ok("fn f() {\n    let x = 2;\n    z();\n}".to_owned())
        );
    }

    #[test]
    fn a_new_line_without_an_old_counterpart_keeps_its_own_indentation() {
        let found = apply("  a\n  b", &edit("a\nb", "a\n  c"));

        assert_eq!(found, Ok("  a\n  c".to_owned()));
    }

    #[test]
    fn crlf_never_matters() {
        let found = apply("a\nb\n", &edit("a\r\nb", "c"));

        assert_eq!(found, Ok("c\n".to_owned()));
    }

    #[test]
    fn a_miss_names_the_closest_numbered_lines() {
        let found = apply("one\ntwo\nthree", &edit("two\nfour", "x"));

        assert_eq!(
            found,
            Err(
                "no match for oldText:\ntwo\nfour\nclosest lines:\n    2: two\n    3: three"
                    .to_owned()
            )
        );
        assert_eq!(
            apply("one", &edit("zzz", "x")),
            Err("no match for oldText:\nzzz".to_owned())
        );
        assert_eq!(
            apply("one", &edit("", "x")),
            Err("oldText is empty".to_owned())
        );
    }

    #[test]
    fn the_diff_is_unified_and_fenced() {
        assert_eq!(
            diff("/w/a", "a\nb\n", "a\nc\n"),
            "```diff\n--- /w/a\n+++ /w/a\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n```"
        );
    }
}
