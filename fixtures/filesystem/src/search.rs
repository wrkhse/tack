use std::fmt::Write;

use globset::{Glob, GlobBuilder, GlobMatcher, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use tack::{Content, Cx, Deny, Kind, ReadFiles, Schema};

/// How far one search goes.
#[derive(Clone, Copy)]
struct Limits {
    /// The most entries it looks at.
    visited: usize,
    /// The deepest folder it descends into, below its root.
    depth: usize,
    /// The most paths it returns.
    results: usize,
}

const LIMITS: Limits = Limits {
    visited: 100_000,
    depth: 64,
    results: 10_000,
};

/// The arguments of `search_files`.
#[derive(Deserialize, Schema)]
#[serde(rename_all = "camelCase")]
pub struct SearchFiles {
    /// The folder to search, inside a granted folder.
    path: tack::Path,
    /// A glob on paths relative to the folder: `*.md` one level, `**/*.md` any depth.
    pattern: String,
    /// Globs of relative paths to leave out, folders included with their contents.
    exclude_patterns: Option<Vec<String>>,
}

/// Find paths under a folder whose relative path matches a glob
#[tack::handler]
pub async fn search_files(args: SearchFiles, _: Cx, files: ReadFiles) -> Result<Content, Deny> {
    let pattern = glob(&args.pattern)?.compile_matcher();
    let mut excludes = GlobSetBuilder::new();
    for exclude in args.exclude_patterns.iter().flatten() {
        excludes.add(glob(exclude)?);
    }
    let excludes = excludes.build().map_err(|error| invalid(&error))?;

    let filter = Filter { pattern, excludes };
    let mut found = walk(files, &args.path, &filter, LIMITS).await?;
    found.paths.sort();
    if found.paths.is_empty() {
        return Ok(Content::text(format!(
            "No matches found for pattern '{}' under {}.",
            args.pattern, args.path
        )));
    }
    let mut text = found.paths.join("\n");
    if found.truncated {
        let _ = write!(
            text,
            "\n(stopped after {} matches or {} entries)",
            LIMITS.results, LIMITS.visited
        );
    }
    if found.skipped > 0 {
        let _ = write!(
            text,
            "\n({} folders below could not be read)",
            found.skipped
        );
    }

    Ok(Content::text(text))
}

struct Filter {
    pattern: GlobMatcher,
    excludes: GlobSet,
}

struct Found {
    paths: Vec<String>,
    truncated: bool,
    /// Folders below the root that could not be listed.
    skipped: usize,
}

/// Walks `root` depth first without following symbolic links. A folder below
/// the root that cannot be listed, as one the sandbox refuses, is skipped and
/// counted; the root itself must be readable.
async fn walk(
    files: ReadFiles,
    root: &tack::Path,
    filter: &Filter,
    limits: Limits,
) -> Result<Found, Deny> {
    let mut found = Found {
        paths: Vec::new(),
        truncated: false,
        skipped: 0,
    };
    let mut visited: usize = 0;
    let mut stack = vec![(root.clone(), String::new(), 0)];

    while let Some((folder, relative, depth)) = stack.pop() {
        let entries = match files.list(&folder).await {
            Ok(entries) => entries,
            Err(deny) if depth == 0 => return Err(deny),
            Err(_) => {
                found.skipped = found.skipped.saturating_add(1);
                continue;
            }
        };
        for entry in entries {
            visited = visited.saturating_add(1);
            if visited > limits.visited || found.paths.len() == limits.results {
                found.truncated = true;
                return Ok(found);
            }
            let path = if relative.is_empty() {
                entry.name.clone()
            } else {
                format!("{relative}/{}", entry.name)
            };
            if filter.excludes.is_match(&path) {
                continue;
            }
            let full = folder.join(&entry.name);
            if filter.pattern.is_match(&path) {
                found.paths.push(full.to_string());
            }
            if entry.kind == Kind::Dir && depth < limits.depth {
                stack.push((full, path, depth.saturating_add(1)));
            }
        }
    }

    Ok(found)
}

fn glob(pattern: &str) -> Result<Glob, Deny> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map_err(|error| invalid(&error))
}

fn invalid(error: &globset::Error) -> Deny {
    Deny::Invalid {
        reason: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use tack::Capability;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        /// `a.md`, `b.md`, `one/c.md` and `one/two/d.md`.
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!("tack-search-{name}-{nanos}"));
            fs::create_dir_all(dir.join("one/two")).expect("folders");
            for file in ["a.md", "b.md", "one/c.md", "one/two/d.md"] {
                fs::write(dir.join(file), "").expect("file");
            }
            Self(dir)
        }

        fn walk(&self, root: &str, limits: Limits) -> Result<Found, Deny> {
            let filter = Filter {
                pattern: glob("**/*.md").expect("glob").compile_matcher(),
                excludes: GlobSet::empty(),
            };
            let root = tack::Path::from(self.0.join(root));
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("runtime");
            runtime.block_on(walk(ReadFiles::given(), &root, &filter, limits))
        }

        fn names(&self, found: &Found) -> Vec<String> {
            let mut names: Vec<_> = found
                .paths
                .iter()
                .map(|path| path.replace(&format!("{}/", self.0.display()), ""))
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0.join("one"), fs::Permissions::from_mode(0o755));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const WIDE: Limits = Limits {
        visited: 100,
        depth: 10,
        results: 100,
    };

    #[test]
    fn the_limits_are_the_documented_ones() {
        assert_eq!(
            (LIMITS.visited, LIMITS.depth, LIMITS.results),
            (100_000, 64, 10_000)
        );
    }

    #[test]
    fn a_walk_finds_every_depth_within_its_limits() {
        let scratch = Scratch::new("all");

        let found = scratch.walk("", WIDE).expect("walk");

        assert_eq!(
            scratch.names(&found),
            ["a.md", "b.md", "one/c.md", "one/two/d.md"]
        );
        assert!(!found.truncated);
    }

    #[test]
    fn depth_stops_the_descent() {
        let scratch = Scratch::new("depth");

        let found = scratch.walk("", Limits { depth: 1, ..WIDE }).expect("walk");

        assert_eq!(scratch.names(&found), ["a.md", "b.md", "one/c.md"]);
        assert!(!found.truncated);
    }

    #[test]
    fn results_and_visits_stop_the_walk_and_say_so() {
        let scratch = Scratch::new("bounded");
        // Six entries: a.md, b.md, one, and below it c.md, two, d.md.
        let exact = scratch
            .walk("", Limits { visited: 6, ..WIDE })
            .expect("walk");
        let short = scratch
            .walk("", Limits { visited: 5, ..WIDE })
            .expect("walk");
        let results = scratch
            .walk("", Limits { results: 2, ..WIDE })
            .expect("walk");
        let all = scratch
            .walk("", Limits { results: 4, ..WIDE })
            .expect("walk");

        assert_eq!((exact.paths.len(), exact.truncated), (4, false));
        assert!(short.truncated);
        assert_eq!((results.paths.len(), results.truncated), (2, true));
        assert_eq!((all.paths.len(), all.truncated), (4, false));
    }

    #[test]
    fn an_unreadable_root_fails_and_an_unreadable_folder_below_is_skipped() {
        let scratch = Scratch::new("unreadable");
        fs::set_permissions(scratch.0.join("one"), fs::Permissions::from_mode(0o000))
            .expect("chmod");

        let below = scratch.walk("", WIDE).expect("walk");
        let root = scratch.walk("one", WIDE);
        let missing = scratch.walk("missing", WIDE);

        assert_eq!(scratch.names(&below), ["a.md", "b.md"]);
        assert_eq!(below.skipped, 1);
        let args = SearchFiles {
            path: tack::Path::from(scratch.0.clone()),
            pattern: "**/*.md".to_owned(),
            exclude_patterns: None,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let reply = runtime
            .block_on(search_files(args, Cx::new(), ReadFiles::given()))
            .expect("search");
        assert!(
            reply
                .as_text()
                .ends_with("b.md\n(1 folders below could not be read)"),
            "{}",
            reply.as_text()
        );
        assert!(
            matches!(root, Err(Deny::FsDenied { .. })),
            "{:?}",
            root.err()
        );
        assert!(matches!(missing, Err(Deny::FsFailed { .. })));
    }
}
