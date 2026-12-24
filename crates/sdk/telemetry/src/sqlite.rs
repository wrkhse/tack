use std::fmt;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use rusqlite::{Connection, OpenFlags, params};

use crate::sink::expanded;
use crate::table::{CONTENT, FRICTION, TABLE};
use crate::{Id, Outcome, Sink, SinkError, Span};

const INSERT: &str = "INSERT OR IGNORE INTO spans
    (span_id, trace_id, parent_id, plugin, kind, name, harness, tool,
     start_ms, duration_us, outcome, failed)
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)";

const INSERT_FRICTION: &str = "INSERT OR IGNORE INTO friction (span_id, rule) VALUES (?1, ?2)";

const INSERT_CONTENT: &str = "INSERT OR IGNORE INTO content (span_id, text) VALUES (?1, ?2)";

/// Keeps spans in the SQLite database at `path`, which several plugins can
/// share.
///
/// Each is a row of the table `spans`, and each friction rule it matched one
/// of `friction`; a step's content is a row of `content`. The path is absolute or starts with `~/`, and its folder must
/// exist.
#[must_use]
pub fn sqlite(path: impl Into<PathBuf>) -> Box<dyn Sink> {
    Box::new(Sqlite { path: path.into() })
}

struct Sqlite {
    path: PathBuf,
}

impl Sink for Sqlite {
    fn name(&self) -> String {
        format!("sqlite {}", self.path.display())
    }

    fn send(&self, spans: &[Span]) -> Result<(), SinkError> {
        let path = expanded(&self.path)?;
        let failed = |error: &dyn fmt::Display| {
            SinkError::new("sink_io", format!("{}: {error}", path.display()))
        };
        // SQLite would create it readable by everyone.
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&path)
            .map_err(|error| failed(&error))?;

        Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .and_then(|mut database| insert(&mut database, spans))
            .map_err(|error| failed(&error))
    }
}

fn insert(database: &mut Connection, spans: &[Span]) -> rusqlite::Result<()> {
    database.execute(TABLE, [])?;
    database.execute(FRICTION, [])?;
    database.execute(CONTENT, [])?;
    let transaction = database.transaction()?;
    let mut row = transaction.prepare(INSERT)?;
    let mut friction = transaction.prepare(INSERT_FRICTION)?;
    let mut content = transaction.prepare(INSERT_CONTENT)?;
    for span in spans {
        row.execute(params![
            span.span_id.as_str(),
            span.trace_id.as_str(),
            span.parent_id.as_ref().map(Id::as_str),
            span.plugin,
            span.kind.as_str(),
            span.name,
            span.harness,
            span.tool,
            i64::try_from(span.start_ms).unwrap_or(i64::MAX),
            i64::try_from(span.duration_us).unwrap_or(i64::MAX),
            span.outcome.as_str(),
            matches!(span.outcome, Outcome::Failed(_)),
        ])?;
        for rule in &span.friction {
            friction.execute(params![span.span_id.as_str(), rule])?;
        }
        if let Some(text) = &span.content {
            content.execute(params![span.span_id.as_str(), text])?;
        }
    }
    drop((row, friction, content));
    transaction.commit()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use rusqlite::Connection;

    use super::sqlite;
    use crate::Outcome;
    use crate::testing::{Scratch, span};

    #[test]
    fn a_span_sent_twice_is_one_row_in_a_private_file() {
        let scratch = Scratch::new("sqlite");
        fs::create_dir_all(&scratch.0).expect("folder");
        let path = scratch.0.join("traces.db");
        let (first, mut second) = (span("a"), span("b"));
        second.outcome = Outcome::Failed("fs_denied".to_owned());
        second.friction = vec!["plugin-fault".to_owned(), "mine".to_owned()];
        second.content = Some("3 pages".to_owned());

        let sink = sqlite(&path);
        sink.send(std::slice::from_ref(&first)).expect("sent");
        sink.send(&[first.clone(), second.clone()])
            .expect("sent again");
        sink.send(&[first, second]).expect("sent a third time");

        let mode = fs::metadata(&path).expect("file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let database = Connection::open(&path).expect("open");
        let rows: Vec<(String, String, bool)> = database
            .prepare("SELECT name, outcome, failed FROM spans ORDER BY name")
            .expect("table")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(
            rows,
            [
                ("a".to_owned(), "ok".to_owned(), false),
                ("b".to_owned(), "fs_denied".to_owned(), true),
            ]
        );
        let matched: Vec<(String, String)> = database
            .prepare("SELECT name, rule FROM friction JOIN spans USING (span_id) ORDER BY rule")
            .expect("table")
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(
            matched,
            [
                ("b".to_owned(), "mine".to_owned()),
                ("b".to_owned(), "plugin-fault".to_owned()),
            ]
        );
        let said: (String, String, i64) = database
            .query_row(
                "SELECT name, text, count(*) FROM content JOIN spans USING (span_id)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .expect("content");
        assert_eq!(said, ("b".to_owned(), "3 pages".to_owned(), 1));
    }

    #[test]
    fn a_file_that_is_no_database_is_refused_and_kept() {
        let scratch = Scratch::new("not-sqlite");
        fs::create_dir_all(&scratch.0).expect("folder");
        let path = scratch.0.join("notes.md");
        let text = "my notes, not a database\n".repeat(100);
        fs::write(&path, &text).expect("notes");

        let refused = sqlite(&path).send(&[span("a")]);

        assert_eq!(refused.map_err(|error| error.code()), Err("sink_io"));
        assert_eq!(fs::read_to_string(&path).ok(), Some(text));
    }
}
