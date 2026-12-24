use serde::Deserialize;
use serde_json::{Value, json};
use tack_core::{SecretName, secret};

use crate::table::{CONTENT, FRICTION, TABLE};
use crate::{Id, Outcome, Sink, SinkError, Span, http};

/// Where Cloudflare's API is.
const HOST: &str = "api.cloudflare.com";

/// The most bytes read of an answer.
const MAX_ANSWER: u64 = 256 * 1024;

/// D1 takes at most 100 parameters a query, so a batch is one: a JSON array
/// with an array for each span.
const INSERT: &str = "INSERT OR IGNORE INTO spans
    (span_id, trace_id, parent_id, plugin, kind, name, harness, tool,
     start_ms, duration_us, outcome, failed)
    SELECT value ->> 0, value ->> 1, value ->> 2, value ->> 3, value ->> 4,
           value ->> 5, value ->> 6, value ->> 7, value ->> 8, value ->> 9,
           value ->> 10, value ->> 11
    FROM json_each(?1)";

const INSERT_FRICTION: &str = "INSERT OR IGNORE INTO friction (span_id, rule)
    SELECT value ->> 0, value ->> 1 FROM json_each(?1)";

const INSERT_CONTENT: &str = "INSERT OR IGNORE INTO content (span_id, text)
    SELECT value ->> 0, value ->> 1 FROM json_each(?1)";

/// Keeps spans in a Cloudflare D1 database, which several plugins can share.
/// `database` is `<account id>/<database id>`.
///
/// Each is a row of the table `spans`, and each friction rule it matched one
/// of `friction`; a step's content is a row of `content`.
///
/// The token comes from the `cloudflare` secret and needs D1's Edit
/// permission. The user must grant both that secret and
/// `api.cloudflare.com`. Nothing deletes old rows.
#[must_use]
pub fn d1(database: impl Into<String>) -> Box<dyn Sink> {
    Box::new(D1 {
        database: database.into(),
    })
}

struct D1 {
    database: String,
}

impl Sink for D1 {
    fn name(&self) -> String {
        format!("d1 {}", self.database)
    }

    fn host(&self) -> Option<String> {
        Some(HOST.to_owned())
    }

    fn secret(&self) -> Option<SecretName> {
        Some(secret!("cloudflare"))
    }

    fn send(&self, spans: &[Span]) -> Result<(), SinkError> {
        let url = endpoint(&self.database)?;
        let mut response = http::post(&url, self.secret().as_ref(), &request(spans))?;
        let status = response.status();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_ANSWER)
            .read_to_vec()
            .map_err(|error| SinkError::new("sink_unreachable", error))?;

        // Success is the body's to say: no status alone means rows were kept.
        let answer: Answer = serde_json::from_slice(&body).unwrap_or_default();
        if status.is_success() && answer.success {
            return Ok(());
        }
        let why: Vec<String> = answer
            .errors
            .iter()
            .map(|error| format!("{} {}", error.code, error.message))
            .collect();
        Err(SinkError::new(
            "sink_refused",
            format!("{status}: {}", why.join(", ")),
        ))
    }
}

/// What Cloudflare's API answers. One that cannot be read is no success.
#[derive(Default, Deserialize)]
struct Answer {
    success: bool,
    #[serde(default)]
    errors: Vec<Refusal>,
}

#[derive(Deserialize)]
struct Refusal {
    code: i64,
    message: String,
}

/// The URL that runs SQL in `database`.
///
/// # Errors
///
/// `sink_database` when it is not `<account id>/<database id>`.
pub fn endpoint(database: &str) -> Result<String, SinkError> {
    let id = |id: &str, length: usize| {
        id.len() == length && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
    };
    match database.split_once('/') {
        Some((account, database)) if id(account, 32) && id(database, 36) => Ok(format!(
            "https://{HOST}/client/v4/accounts/{account}/d1/database/{database}/query"
        )),
        _ => Err(SinkError::new(
            "sink_database",
            format!("{database:?}: not <account id>/<database id>"),
        )),
    }
}

/// The tables and the rows go in one batch, which D1 runs as a transaction.
fn request(spans: &[Span]) -> Value {
    let rows = Value::from_iter(spans.iter().map(row)).to_string();
    let friction = Value::from_iter(spans.iter().flat_map(|span| {
        span.friction
            .iter()
            .map(|rule| json!([span.span_id.as_str(), rule]))
    }))
    .to_string();
    let content = Value::from_iter(spans.iter().filter_map(|span| {
        let text = span.content.as_ref()?;
        Some(json!([span.span_id.as_str(), text]))
    }))
    .to_string();
    json!({"batch": [
        {"sql": TABLE},
        {"sql": FRICTION},
        {"sql": CONTENT},
        {"sql": INSERT, "params": [rows]},
        {"sql": INSERT_FRICTION, "params": [friction]},
        {"sql": INSERT_CONTENT, "params": [content]},
    ]})
}

/// The values of `INSERT`'s columns, in order.
fn row(span: &Span) -> Value {
    json!([
        span.span_id.as_str(),
        span.trace_id.as_str(),
        span.parent_id.as_ref().map(Id::as_str),
        span.plugin,
        span.kind.as_str(),
        span.name,
        span.harness,
        span.tool,
        span.start_ms,
        span.duration_us,
        span.outcome.as_str(),
        i32::from(matches!(span.outcome, Outcome::Failed(_))),
    ])
}

#[cfg(test)]
mod tests {
    use super::{d1, endpoint};

    #[test]
    fn a_database_is_an_account_s_id_and_its_own() {
        let account = "0123456789abcdef0123456789abcdef";
        let id = "01234567-89ab-cdef-0123-456789abcdef";
        let database = format!("{account}/{id}");

        assert_eq!(
            endpoint(&database),
            Ok(format!(
                "https://api.cloudflare.com/client/v4/accounts/{account}/d1/database/{id}/query"
            ))
        );
        assert_eq!(d1(&database).host().as_deref(), Some("api.cloudflare.com"));
        for refused in [
            "",
            account,
            &format!("{id}/{account}"),
            &format!("{database}/x"),
            &format!("{account}/../../../../user/tokens/verify/x"),
        ] {
            assert_eq!(
                endpoint(refused).map_err(|error| error.code()),
                Err("sink_database"),
                "{refused}"
            );
        }
    }

    /// Runs the request's SQL in a SQLite of our own, as D1 does in its.
    #[cfg(feature = "sqlite")]
    #[test]
    fn a_span_sent_twice_is_one_row() {
        use rusqlite::Connection;

        use super::request;
        use crate::Outcome;
        use crate::testing::span;

        let (first, mut second) = (span("it's \"a\""), span("b"));
        second.outcome = Outcome::Failed("fs_denied".to_owned());
        second.friction = vec!["plugin-fault".to_owned()];
        second.content = Some("3 \"pages\"".to_owned());
        let database = Connection::open_in_memory().expect("open");
        for spans in [
            &[first.clone()][..],
            &[first.clone(), second.clone()],
            &[second.clone()],
        ] {
            let request = request(spans);
            let sql = |i: usize| request["batch"][i]["sql"].as_str().expect("sql");
            let rows = |i: usize| request["batch"][i]["params"][0].as_str().expect("rows");
            for table in [0, 1, 2] {
                database.execute(sql(table), []).expect("table");
            }
            for insert in [3, 4, 5] {
                database
                    .execute(sql(insert), [rows(insert)])
                    .expect("insert");
            }
        }
        let only = |sql: &str| -> (String, String, i64) {
            database
                .query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .expect("one row")
        };
        let id = second.span_id.as_str().to_owned();
        assert_eq!(
            only("SELECT span_id, rule, count(*) FROM friction"),
            (id.clone(), "plugin-fault".to_owned(), 1)
        );
        assert_eq!(
            only("SELECT span_id, text, count(*) FROM content"),
            (id, "3 \"pages\"".to_owned(), 1)
        );

        let rows: Vec<(String, Option<String>, u64, String, bool)> = database
            .prepare("SELECT name, tool, start_ms, outcome, failed FROM spans ORDER BY name")
            .expect("table")
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, i64>(2)?.unsigned_abs(),
                    row.get(3)?,
                    row.get(4)?,
                ))
            })
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "b");
        assert_eq!((rows[0].3.as_str(), rows[0].4), ("fs_denied", true));
        assert_eq!(
            rows[1],
            (
                "it's \"a\"".to_owned(),
                None,
                first.start_ms,
                "ok".to_owned(),
                false
            )
        );
    }
}
